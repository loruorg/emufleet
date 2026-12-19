//! One connection to an emulator's gRPC service.

use super::control::emulator_controller_client::EmulatorControllerClient;
use super::control::image_format::ImgFormat;
use super::control::rotation::SkinRotation;
use super::control::{EmulatorStatus, Image, ImageFormat, KeyboardEvent, Touch, TouchEvent};
use super::discovery::Endpoint;
use std::fmt;
use std::future::Future;
use std::time::Duration;
use tonic::codec::Streaming;
use tonic::metadata::{Ascii, MetadataValue};
use tonic::service::Interceptor;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;

/// Longest wait for a TCP connection on loopback.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// Longest wait for one call that is not a stream.
const CALL_TIMEOUT: Duration = Duration::from_secs(3);
/// The largest message read: a full-size RGBA frame of a 2560x1600 tablet is
/// 16 MB.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;

/// A call that failed, with what was attempted and what came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrpcError(pub String);

impl fmt::Display for GrpcError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

impl std::error::Error for GrpcError {}

fn failed(attempted: &str, detail: impl fmt::Display) -> GrpcError {
  GrpcError(format!("gRPC {attempted} failed: {detail}"))
}

/// Adds the token to every call.
#[derive(Clone)]
pub struct Bearer(Option<MetadataValue<Ascii>>);

impl Interceptor for Bearer {
  fn call(&mut self, mut request: tonic::Request<()>) -> Result<tonic::Request<()>, tonic::Status> {
    if let Some(value) = &self.0 {
      request
        .metadata_mut()
        .insert("authorization", value.clone());
    }
    Ok(request)
  }
}

type Client = EmulatorControllerClient<InterceptedService<Channel, Bearer>>;

/// The emulator's controller service, connected and proved to answer.
#[derive(Clone)]
pub struct Controller {
  client: Client,
  /// The touch panel in pixels, before any rotation: `hw.lcd.width` and
  /// `hw.lcd.height`.
  panel: (u32, u32),
}

impl Controller {
  /// Connect, and read the panel size. The call proves the token too: a wrong
  /// one is refused here, not on the first touch.
  pub async fn connect(endpoint: &Endpoint) -> Result<Self, GrpcError> {
    let channel =
      tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{}", endpoint.port))
        .map_err(|e| failed("connect", e))?
        .connect_timeout(CONNECT_TIMEOUT)
        .tcp_nodelay(true)
        .connect()
        .await
        .map_err(|e| failed("connect", e))?;
    let bearer = match &endpoint.token {
      Some(token) => Bearer(Some(format!("Bearer {token}").parse().map_err(|_| {
        GrpcError("The gRPC token has characters a header cannot carry.".into())
      })?)),
      None => Bearer(None),
    };
    let client = EmulatorControllerClient::with_interceptor(channel, bearer)
      .max_decoding_message_size(MAX_MESSAGE);
    let mut status_client = client.clone();
    let status = timed("getStatus", status_client.get_status(())).await?;
    let panel = panel_size(&status).ok_or_else(|| {
      GrpcError("The emulator's hardware settings have no hw.lcd.width and hw.lcd.height.".into())
    })?;
    Ok(Self { client, panel })
  }

  /// The touch panel in pixels, before any rotation.
  pub fn panel(&self) -> (u32, u32) {
    self.panel
  }

  /// The emulator's rotation now, from a screenshot one pixel wide.
  pub async fn rotation(&self) -> Result<SkinRotation, GrpcError> {
    let mut client = self.client.clone();
    let image = timed("getScreenshot", client.get_screenshot(rgba(1, 1))).await?;
    Ok(rotation_of(&image))
  }

  /// Frames each time the screen changes, as RGBA no larger than
  /// `width`x`height`. Zero is the full size.
  pub async fn frames(&self, width: u32, height: u32) -> Result<Streaming<Image>, GrpcError> {
    let mut client = self.client.clone();
    timed(
      "streamScreenshot",
      client.stream_screenshot(rgba(width, height)),
    )
    .await
  }

  /// Send touch points, in touch-panel pixels.
  pub async fn touch(&self, touches: Vec<Touch>) -> Result<(), GrpcError> {
    let mut client = self.client.clone();
    let event = TouchEvent {
      touches,
      display: 0,
    };
    timed("sendTouch", client.send_touch(event)).await
  }

  /// Send one keyboard event.
  pub async fn key(&self, event: KeyboardEvent) -> Result<(), GrpcError> {
    let mut client = self.client.clone();
    timed("sendKey", client.send_key(event)).await
  }
}

async fn timed<T>(
  attempted: &str,
  call: impl Future<Output = Result<tonic::Response<T>, tonic::Status>>,
) -> Result<T, GrpcError> {
  match tokio::time::timeout(CALL_TIMEOUT, call).await {
    Ok(Ok(response)) => Ok(response.into_inner()),
    Ok(Err(status)) => Err(failed(attempted, status.message())),
    Err(_) => Err(failed(attempted, format!("no answer in {CALL_TIMEOUT:?}"))),
  }
}

fn rgba(width: u32, height: u32) -> ImageFormat {
  ImageFormat {
    format: ImgFormat::Rgba8888.into(),
    width,
    height,
    ..ImageFormat::default()
  }
}

/// `hw.lcd.width` and `hw.lcd.height` from the hardware settings. Pure.
pub fn panel_size(status: &EmulatorStatus) -> Option<(u32, u32)> {
  let entries = &status.hardware_config.as_ref()?.entry;
  let value = |key: &str| {
    entries
      .iter()
      .find(|entry| entry.key == key)
      .and_then(|entry| entry.value.trim().parse::<u32>().ok())
      .filter(|value| *value > 0)
  };
  Some((value("hw.lcd.width")?, value("hw.lcd.height")?))
}

/// The emulator's rotation that an image was turned by. Pure.
pub fn rotation_of(image: &Image) -> SkinRotation {
  image
    .format
    .as_ref()
    .and_then(|format| format.rotation.as_ref())
    .and_then(|rotation| SkinRotation::try_from(rotation.rotation).ok())
    .unwrap_or(SkinRotation::Portrait)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::grpc::control::{Entry, EntryList, Rotation};

  fn status(entries: &[(&str, &str)]) -> EmulatorStatus {
    EmulatorStatus {
      hardware_config: Some(EntryList {
        entry: entries
          .iter()
          .map(|(key, value)| Entry {
            key: (*key).to_string(),
            value: (*value).to_string(),
          })
          .collect(),
      }),
      ..EmulatorStatus::default()
    }
  }

  #[test]
  fn the_panel_size_comes_from_the_hardware_settings() {
    let reported = status(&[
      ("hw.lcd.height", "2400"),
      ("hw.lcd.density", "420"),
      ("hw.lcd.width", "1080"),
    ]);
    assert_eq!(panel_size(&reported), Some((1080, 2400)));
    assert_eq!(panel_size(&status(&[("hw.lcd.width", "1080")])), None);
    assert_eq!(
      panel_size(&status(&[("hw.lcd.width", "0"), ("hw.lcd.height", "9")])),
      None
    );
    assert_eq!(panel_size(&EmulatorStatus::default()), None);
  }

  #[test]
  fn an_image_without_a_rotation_is_upright() {
    assert_eq!(rotation_of(&Image::default()), SkinRotation::Portrait);
    let turned = Image {
      format: Some(ImageFormat {
        rotation: Some(Rotation {
          rotation: SkinRotation::ReverseLandscape.into(),
          ..Rotation::default()
        }),
        ..ImageFormat::default()
      }),
      ..Image::default()
    };
    assert_eq!(rotation_of(&turned), SkinRotation::ReverseLandscape);
  }

  #[test]
  fn the_token_header_is_sent_only_when_there_is_a_token() {
    let mut open = Bearer(None);
    let request = open.call(tonic::Request::new(())).expect("passes");
    assert!(request.metadata().get("authorization").is_none());
    let mut closed = Bearer(Some("Bearer abc".parse().expect("ascii")));
    let request = closed.call(tonic::Request::new(())).expect("passes");
    assert_eq!(
      request
        .metadata()
        .get("authorization")
        .map(|v| v.to_str().ok()),
      Some(Some("Bearer abc"))
    );
  }
}
