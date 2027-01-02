package com.emufleet.reader;

import android.app.Activity;
import android.app.ActivityManager;
import android.bluetooth.BluetoothAdapter;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.ApplicationInfo;
import android.content.pm.FeatureInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Rect;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraManager;
import android.location.Location;
import android.location.LocationManager;
import android.media.AudioManager;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.net.ConnectivityManager;
import android.net.LinkAddress;
import android.net.LinkProperties;
import android.net.NetworkCapabilities;
import android.net.RouteInfo;
import android.net.wifi.ScanResult;
import android.net.wifi.WifiInfo;
import android.net.wifi.WifiManager;
import android.os.BatteryManager;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.PowerManager;
import android.os.StatFs;
import android.os.SystemClock;
import android.provider.Settings;
import android.system.Os;
import android.telephony.CellInfo;
import android.telephony.SubscriptionInfo;
import android.telephony.SubscriptionManager;
import android.telephony.TelephonyManager;
import android.text.format.DateFormat;
import android.util.DisplayMetrics;
import android.util.SizeF;
import android.view.Display;
import android.view.DisplayCutout;
import android.view.RoundedCorner;
import android.view.WindowInsets;
import android.view.WindowManager;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.BufferedReader;
import java.io.File;
import java.io.InputStreamReader;
import java.net.Inet4Address;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.Arrays;
import java.util.Collection;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.TimeZone;
import java.util.concurrent.ConcurrentHashMap;

/** Each value from the classes, the files and the programs that apps use for it, in the units of the phone. */
@SuppressWarnings("deprecation")
final class Facts {
    private interface Question {
        Object ask() throws Throwable;
    }

    private final Activity app;
    private final WindowInsets insets;
    private final JSONObject facts = new JSONObject();

    Facts(Activity app, WindowInsets insets) {
        this.app = app;
        this.insets = insets;
    }

    /** One answer. An error is an answer too: {@code {"error": "SecurityException"}}. */
    private void put(String path, String way, Question question) throws JSONException {
        Object answer;
        try {
            answer = question.ask();
        } catch (Throwable e) {
            answer = new JSONObject().put("error", e.getClass().getSimpleName()).put("message", "" + e.getMessage());
        }
        if (!facts.has(path)) {
            facts.put(path, new JSONObject());
        }
        facts.getJSONObject(path).put(way, answer == null ? JSONObject.NULL : answer);
    }

    private interface Part {
        void read() throws Exception;
    }

    /** One group of values. When the way to the group is closed, the others still answer. */
    private void part(String group, Part part) throws JSONException {
        try {
            part.read();
        } catch (Throwable e) {
            put(group, "start", () -> {
                throw e;
            });
        }
    }

    JSONObject all() throws JSONException {
        part("identity", this::identity);
        part("build", this::build);
        part("processor", this::processor);
        part("memory", this::memory);
        part("screen", this::screen);
        part("battery", this::battery);
        part("place", this::place);
        part("network", this::network);
        part("sim", this::sim);
        part("bluetooth", this::bluetooth);
        part("sensors", this::sensors);
        part("cameras", this::cameras);
        part("audio", this::sound);
        part("features", this::packages);
        part("region", this::region);
        put("contacts", "java", () -> People.contacts(app.getContentResolver()));
        put("messages", "java", () -> People.messages(app.getContentResolver()));
        put("calls", "java", () -> People.calls(app.getContentResolver()));
        put("calendar", "java", () -> People.calendar(app.getContentResolver()));
        part("graphics", () -> {
            for (Graphics.Fact fact : Graphics.read()) {
                put(fact.path, "gl", () -> fact.value);
            }
        });
        return facts;
    }

    private void identity() throws JSONException {
        put("identity.model", "java", () -> Build.MODEL);
        put("identity.manufacturer", "java", () -> Build.MANUFACTURER);
        put("identity.brand", "java", () -> Build.BRAND);
        put("identity.device", "java", () -> Build.DEVICE);
        put("identity.product", "java", () -> Build.PRODUCT);
        put("identity.board", "java", () -> Build.BOARD);
        put("identity.hardware", "java", () -> Build.HARDWARE);
        put("identity.bootloader", "java", () -> Build.BOOTLOADER);
        put("identity.radio", "java", Build::getRadioVersion);
        put("identity.soc_manufacturer", "java", () -> Build.SOC_MANUFACTURER);
        put("identity.soc_model", "java", () -> Build.SOC_MODEL);
        put("identity.serial", "java", Build::getSerial);
        put("identity.name", "settings", () -> Settings.Global.getString(app.getContentResolver(), "device_name"));
        put("identity.android_id", "settings",
                () -> Settings.Secure.getString(app.getContentResolver(), Settings.Secure.ANDROID_ID));
        String[][] names = {{"model", "ro.product.model"}, {"manufacturer", "ro.product.manufacturer"},
            {"brand", "ro.product.brand"}, {"device", "ro.product.device"}, {"product", "ro.product.name"},
            {"board", "ro.product.board"}, {"platform", "ro.board.platform"}, {"hardware", "ro.hardware"},
            {"bootloader", "ro.bootloader"}, {"radio", "gsm.version.baseband"},
            {"soc_manufacturer", "ro.soc.manufacturer"}, {"soc_model", "ro.soc.model"}};
        for (String[] name : names) {
            put("identity." + name[0], "getprop", () -> run("getprop", name[1]));
        }
    }

    private void build() throws JSONException {
        put("build.id", "java", () -> Build.ID);
        put("build.display", "java", () -> Build.DISPLAY);
        put("build.fingerprint", "java", () -> Build.FINGERPRINT);
        put("build.incremental", "java", () -> Build.VERSION.INCREMENTAL);
        put("build.security_patch", "java", () -> Build.VERSION.SECURITY_PATCH);
        put("build.base_os", "java", () -> Build.VERSION.BASE_OS);
        put("build.type", "java", () -> Build.TYPE);
        put("build.tags", "java", () -> Build.TAGS);
        put("build.user", "java", () -> Build.USER);
        put("build.host", "java", () -> Build.HOST);
        put("build.time", "java", () -> Build.TIME);
        put("build.release", "java", () -> Build.VERSION.RELEASE);
        put("build.kernel_release", "java", () -> System.getProperty("os.version"));
        put("build.kernel_release", "uname", () -> Os.uname().release);
        put("build.kernel_release", "shell", () -> run("uname", "-r"));
        put("build.kernel_release", "file", () -> read("/proc/version").split(" ")[2]);
        put("build.first_api_level", "getprop", () -> Integer.parseInt(run("getprop", "ro.product.first_api_level")));
        put("build.fingerprint", "getprop", () -> run("getprop", "ro.build.fingerprint"));
        put("build.id", "getprop", () -> run("getprop", "ro.build.id"));
        put("build.incremental", "getprop", () -> run("getprop", "ro.build.version.incremental"));
        put("build.security_patch", "getprop", () -> run("getprop", "ro.build.version.security_patch"));
        put("build.properties", "getprop", () -> {
            JSONObject all = new JSONObject();
            for (String line : run("getprop").split("\n")) {
                String[] parts = line.split("]: \\[", 2);
                if (parts.length == 2) {
                    all.put(parts[0].substring(1), parts[1].substring(0, parts[1].length() - 1));
                }
            }
            return all;
        });
    }

    private void processor() throws JSONException {
        put("processor.abis", "java", () -> list(Arrays.asList(Build.SUPPORTED_ABIS)));
        put("processor.abis", "getprop", () -> list(Arrays.asList(run("getprop", "ro.product.cpu.abilist").split(","))));
        put("processor.count", "java", () -> Runtime.getRuntime().availableProcessors());
        put("processor.count", "shell", () -> Integer.parseInt(run("nproc")));
        put("processor.cores", "file", () -> {
            JSONArray cores = new JSONArray();
            for (String line : read("/proc/cpuinfo").split("\n")) {
                String value = line.substring(line.indexOf(':') + 1).trim();
                if (line.startsWith("processor")) {
                    String folder = "/sys/devices/system/cpu/cpu" + cores.length() + "/cpufreq/cpuinfo_";
                    cores.put(new JSONObject()
                            .put("max_khz", Long.parseLong(read(folder + "max_freq")))
                            .put("min_khz", Long.parseLong(read(folder + "min_freq"))));
                } else if (line.startsWith("CPU implementer")) {
                    cores.getJSONObject(cores.length() - 1).put("implementer", value);
                } else if (line.startsWith("CPU part")) {
                    cores.getJSONObject(cores.length() - 1).put("part", value);
                }
            }
            return cores;
        });
    }

    private void memory() throws JSONException {
        ActivityManager manager = app.getSystemService(ActivityManager.class);
        ActivityManager.MemoryInfo info = new ActivityManager.MemoryInfo();
        manager.getMemoryInfo(info);
        put("memory.total_bytes", "java", () -> info.totalMem);
        put("memory.total_bytes", "file", () -> Long.parseLong(read("/proc/meminfo").split("\\s+")[1]) * 1024);
        put("memory.available_bytes", "java", () -> info.availMem);
        put("memory.is_low_ram", "java", manager::isLowRamDevice);
        put("memory.heap_growth_limit_mb", "java", manager::getMemoryClass);
        put("memory.heap_size_mb", "java", manager::getLargeMemoryClass);
        put("memory.heap_growth_limit_mb", "runtime", () -> Runtime.getRuntime().maxMemory() >> 20);
        StatFs data = new StatFs("/data");
        put("memory.storage_total_bytes", "java", data::getTotalBytes);
        put("memory.storage_free_bytes", "java", data::getAvailableBytes);
    }

    private void screen() throws JSONException {
        WindowManager manager = app.getSystemService(WindowManager.class);
        Display display = app.getDisplay();
        Rect bounds = manager.getMaximumWindowMetrics().getBounds();
        put("screen.width", "window", bounds::width);
        put("screen.height", "window", bounds::height);
        put("screen.width", "mode", () -> display.getMode().getPhysicalWidth());
        put("screen.height", "mode", () -> display.getMode().getPhysicalHeight());
        DisplayMetrics metrics = new DisplayMetrics();
        display.getRealMetrics(metrics);
        put("screen.width", "metrics", () -> metrics.widthPixels);
        put("screen.height", "metrics", () -> metrics.heightPixels);
        put("screen.density", "metrics", () -> metrics.densityDpi);
        put("screen.density", "resources", () -> app.getResources().getConfiguration().densityDpi);
        put("screen.density", "shell", () -> Integer.parseInt(run("wm", "density").replaceAll("\\D", "")));
        put("screen.x_dpi", "metrics", () -> metrics.xdpi);
        put("screen.y_dpi", "metrics", () -> metrics.ydpi);
        put("screen.refresh_rate", "java", display::getRefreshRate);
        put("screen.refresh_rates", "modes", () -> {
            JSONArray all = new JSONArray();
            for (Display.Mode mode : display.getSupportedModes()) {
                all.put(mode.getRefreshRate());
            }
            return all;
        });
        put("screen.hdr", "java", () -> {
            String[] names = {"", "dolby_vision", "hdr10", "hlg", "hdr10_plus"};
            JSONArray all = new JSONArray();
            for (int kind : display.getHdrCapabilities().getSupportedHdrTypes()) {
                all.put(names[kind]);
            }
            return all;
        });
        put("screen.is_wide_color", "java", display::isWideColorGamut);
        put("screen.cutout", "insets", () -> {
            DisplayCutout cutout = insets.getDisplayCutout();
            Rect hole = cutout == null ? new Rect() : cutout.getBoundingRectTop();
            return new JSONObject().put("left", hole.left).put("top", hole.top).put("right", hole.right)
                    .put("bottom", hole.bottom);
        });
        put("screen.corner_radius", "insets", () -> {
            RoundedCorner corner = insets.getRoundedCorner(RoundedCorner.POSITION_TOP_LEFT);
            return corner == null ? 0 : corner.getRadius();
        });
        put("screen.status_bar_height", "insets",
                () -> insets.getInsetsIgnoringVisibility(WindowInsets.Type.statusBars()).top);
        put("screen.navigation_bar_height", "insets",
                () -> insets.getInsetsIgnoringVisibility(WindowInsets.Type.navigationBars()).bottom);
        put("screen.status_bar_height", "resources", () -> size("status_bar_height"));
        put("screen.navigation_bar_height", "resources", () -> size("navigation_bar_height"));
        put("screen.brightness", "settings",
                () -> Settings.System.getInt(app.getContentResolver(), Settings.System.SCREEN_BRIGHTNESS));
        put("screen.is_on_timeout_ms", "settings",
                () -> Settings.System.getInt(app.getContentResolver(), Settings.System.SCREEN_OFF_TIMEOUT));
    }

    private void battery() throws JSONException {
        Intent now = app.registerReceiver(null, new IntentFilter(Intent.ACTION_BATTERY_CHANGED));
        BatteryManager manager = app.getSystemService(BatteryManager.class);
        String[] states = {"", "unknown", "charging", "discharging", "not_charging", "full"};
        String[] health = {"", "unknown", "good", "overheat", "dead", "over_voltage", "unspecified_failure", "cold"};
        put("battery.percent", "intent", () -> now.getIntExtra("level", -1));
        put("battery.percent", "java", () -> manager.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY));
        put("battery.status", "intent", () -> states[now.getIntExtra("status", 0)]);
        put("battery.status", "java", () -> states[manager.getIntProperty(BatteryManager.BATTERY_PROPERTY_STATUS)]);
        put("battery.health", "intent", () -> health[now.getIntExtra("health", 0)]);
        put("battery.plugged", "intent", () -> {
            int plugged = now.getIntExtra("plugged", -1);
            return plugged == 0 ? "none" : plugged == 1 ? "ac" : plugged == 2 ? "usb" : plugged == 4 ? "wireless" : plugged;
        });
        put("battery.temperature", "intent", () -> now.getIntExtra("temperature", -1) / 10.0);
        put("battery.voltage_mv", "intent", () -> now.getIntExtra("voltage", -1));
        put("battery.technology", "intent", () -> now.getStringExtra("technology"));
        put("battery.cycles", "intent", () -> now.getIntExtra(BatteryManager.EXTRA_CYCLE_COUNT, -1));
        put("battery.current_ma", "java",
                () -> manager.getIntProperty(BatteryManager.BATTERY_PROPERTY_CURRENT_NOW) / 1000);
        put("battery.is_power_save", "java", () -> app.getSystemService(PowerManager.class).isPowerSaveMode());
        put("battery.capacity_mah", "profile", () -> {
            Class<?> profile = Class.forName("com.android.internal.os.PowerProfile");
            Object made = profile.getConstructor(Context.class).newInstance(app);
            return profile.getMethod("getBatteryCapacity").invoke(made);
        });
    }

    private void place() throws JSONException {
        LocationManager manager = app.getSystemService(LocationManager.class);
        put("place.is_on", "java", manager::isLocationEnabled);
        put("place.providers", "java", () -> list(manager.getProviders(true)));
        for (String provider : new String[] {"gps", "network", "fused"}) {
            put("place.latitude", provider, () -> last(manager, provider).getLatitude());
            put("place.longitude", provider, () -> last(manager, provider).getLongitude());
        }
        put("place.altitude", "gps", () -> last(manager, "gps").getAltitude());
        put("place.accuracy", "gps", () -> last(manager, "gps").getAccuracy());
        put("place.vertical_accuracy", "gps", () -> last(manager, "gps").getVerticalAccuracyMeters());
        put("place.speed", "gps", () -> last(manager, "gps").getSpeed());
        put("place.bearing", "gps", () -> last(manager, "gps").getBearing());
    }

    private void network() throws JSONException {
        ConnectivityManager manager = app.getSystemService(ConnectivityManager.class);
        put("network.kind", "java", () -> {
            NetworkCapabilities can = manager.getNetworkCapabilities(manager.getActiveNetwork());
            return can == null ? "none" : can.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ? "wifi"
                    : can.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) ? "mobile"
                    : can.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ? "ethernet" : "" + can;
        });
        put("network.is_vpn", "java", () -> !manager.getNetworkCapabilities(manager.getActiveNetwork())
                .hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN));
        put("network.is_metered", "java", manager::isActiveNetworkMetered);
        put("network.is_airplane", "settings",
                () -> Settings.Global.getInt(app.getContentResolver(), Settings.Global.AIRPLANE_MODE_ON) == 1);
        LinkProperties link = manager.getLinkProperties(manager.getActiveNetwork());
        put("network.addresses", "java", () -> {
            JSONArray all = new JSONArray();
            for (LinkAddress address : link.getLinkAddresses()) {
                all.put(address.toString());
            }
            return all;
        });
        put("network.dns", "java", () -> {
            JSONArray all = new JSONArray();
            link.getDnsServers().forEach(server -> all.put(server.getHostAddress()));
            return all;
        });
        put("network.gateway", "java", () -> {
            for (RouteInfo way : link.getRoutes()) {
                if (way.isDefaultRoute() && way.getGateway() instanceof Inet4Address) {
                    return way.getGateway().getHostAddress();
                }
            }
            return null;
        });
        WifiManager wifi = app.getSystemService(WifiManager.class);
        WifiInfo info = wifi.getConnectionInfo();
        put("network.wifi.ssid", "java", () -> info.getSSID().replaceAll("^\"|\"$", ""));
        put("network.wifi.bssid", "java", info::getBSSID);
        put("network.wifi.mac_address", "java", info::getMacAddress);
        put("network.wifi.frequency_mhz", "java", info::getFrequency);
        put("network.wifi.rssi_dbm", "java", info::getRssi);
        put("network.wifi.link_mbps", "java", info::getLinkSpeed);
        put("network.wifi.standard", "java", () -> {
            int kind = info.getWifiStandard();
            return kind == 4 ? "n" : kind == 5 ? "ac" : kind == 6 ? "ax" : kind == 8 ? "be" : "" + kind;
        });
        put("network.wifi.security", "java", () -> {
            int kind = info.getCurrentSecurityType();
            return kind == 0 ? "open" : kind == 2 ? "wpa2" : kind == 4 ? "wpa3" : "" + kind;
        });
        put("network.wifi.nearby", "java", () -> {
            JSONArray all = new JSONArray();
            for (ScanResult one : wifi.getScanResults()) {
                all.put(new JSONObject().put("ssid", one.SSID).put("bssid", one.BSSID)
                        .put("frequency_mhz", one.frequency).put("rssi_dbm", one.level));
            }
            return all;
        });
    }

    private void sim() throws JSONException {
        TelephonyManager phone = app.getSystemService(TelephonyManager.class);
        String[] states = {"unknown", "absent", "pin_required", "puk_required", "network_locked", "ready"};
        put("sim.state", "java", () -> states[phone.getSimState()]);
        put("sim.operator", "java", phone::getSimOperator);
        put("sim.operator_name", "java", phone::getSimOperatorName);
        put("sim.country", "java", phone::getSimCountryIso);
        put("sim.operator", "getprop", () -> run("getprop", "gsm.sim.operator.numeric").split(",")[0]);
        put("sim.slots", "java", phone::getActiveModemCount);
        put("sim.number", "java", phone::getLine1Number);
        put("sim.imei", "java", phone::getImei);
        put("sim.imsi", "java", phone::getSubscriberId);
        put("sim.iccid", "java", phone::getSimSerialNumber);
        SubscriptionManager cards = app.getSystemService(SubscriptionManager.class);
        put("sim.operator_name", "card", () -> {
            SubscriptionInfo card = cards.getActiveSubscriptionInfoList().get(0);
            return card.getCarrierName().toString();
        });
        put("network.mobile.type", "java", () -> {
            int kind = phone.getDataNetworkType();
            return kind == TelephonyManager.NETWORK_TYPE_LTE ? "lte" : kind == TelephonyManager.NETWORK_TYPE_NR ? "nr"
                    : kind == TelephonyManager.NETWORK_TYPE_HSPAP ? "hspa" : "" + kind;
        });
        put("network.mobile.is_roaming", "java", phone::isNetworkRoaming);
        put("network.mobile.signal_dbm", "signal",
                () -> phone.getSignalStrength().getCellSignalStrengths().get(0).getDbm());
        put("network.mobile.signal_dbm", "cell", () -> {
            for (CellInfo one : phone.getAllCellInfo()) {
                if (one.isRegistered()) {
                    return one.getCellSignalStrength().getDbm();
                }
            }
            return null;
        });
    }

    private void bluetooth() throws JSONException {
        BluetoothAdapter own = BluetoothAdapter.getDefaultAdapter();
        put("bluetooth.is_on", "java", own::isEnabled);
        put("bluetooth.address", "java", own::getAddress);
        put("bluetooth.address", "settings",
                () -> Settings.Secure.getString(app.getContentResolver(), "bluetooth_address"));
        put("identity.name", "bluetooth", own::getName);
        put("bluetooth.paired", "java", () -> {
            JSONArray all = new JSONArray();
            own.getBondedDevices().forEach(one -> all.put(one.getName()));
            return all;
        });
    }

    /** Each sensor with the first values that it sends. */
    private void sensors() throws Exception {
        SensorManager manager = app.getSystemService(SensorManager.class);
        List<Sensor> list = manager.getSensorList(Sensor.TYPE_ALL);
        Map<Sensor, float[]> sent = new ConcurrentHashMap<>();
        SensorEventListener ear = new SensorEventListener() {
            @Override
            public void onSensorChanged(SensorEvent event) {
                sent.putIfAbsent(event.sensor, event.values.clone());
            }

            @Override
            public void onAccuracyChanged(Sensor sensor, int accuracy) {}
        };
        HandlerThread thread = new HandlerThread("sensors");
        thread.start();
        for (Sensor one : list) {
            manager.registerListener(ear, one, SensorManager.SENSOR_DELAY_GAME, new Handler(thread.getLooper()));
        }
        Thread.sleep(400);
        manager.unregisterListener(ear);
        thread.quit();
        put("sensors", "java", () -> {
            JSONArray all = new JSONArray();
            for (Sensor one : list) {
                JSONObject entry = new JSONObject().put("name", one.getName()).put("vendor", one.getVendor())
                        .put("type", one.getStringType()).put("version", one.getVersion())
                        .put("range", one.getMaximumRange()).put("resolution", one.getResolution())
                        .put("power_ma", one.getPower()).put("min_delay_us", one.getMinDelay())
                        .put("max_delay_us", one.getMaxDelay()).put("is_wake_up", one.isWakeUpSensor());
                if (sent.containsKey(one)) {
                    entry.put("values", floats(sent.get(one)));
                }
                all.put(entry);
            }
            return all;
        });
    }

    private void cameras() throws JSONException {
        CameraManager manager = app.getSystemService(CameraManager.class);
        put("cameras", "java", () -> {
            String[] facing = {"front", "back", "external"};
            String[] levels = {"limited", "full", "legacy", "level_3", "external"};
            JSONArray all = new JSONArray();
            for (String id : manager.getCameraIdList()) {
                CameraCharacteristics one = manager.getCameraCharacteristics(id);
                SizeF size = one.get(CameraCharacteristics.SENSOR_INFO_PHYSICAL_SIZE);
                all.put(new JSONObject()
                        .put("facing", facing[one.get(CameraCharacteristics.LENS_FACING)])
                        .put("level", levels[one.get(CameraCharacteristics.INFO_SUPPORTED_HARDWARE_LEVEL)])
                        .put("orientation", one.get(CameraCharacteristics.SENSOR_ORIENTATION))
                        .put("width", one.get(CameraCharacteristics.SENSOR_INFO_PIXEL_ARRAY_SIZE).getWidth())
                        .put("height", one.get(CameraCharacteristics.SENSOR_INFO_PIXEL_ARRAY_SIZE).getHeight())
                        .put("sensor_width", size.getWidth())
                        .put("sensor_height", size.getHeight())
                        .put("has_flash", one.get(CameraCharacteristics.FLASH_INFO_AVAILABLE))
                        .put("apertures", floats(one.get(CameraCharacteristics.LENS_INFO_AVAILABLE_APERTURES)))
                        .put("focal_lengths", floats(one.get(CameraCharacteristics.LENS_INFO_AVAILABLE_FOCAL_LENGTHS))));
            }
            return all;
        });
    }

    private void sound() throws JSONException {
        AudioManager manager = app.getSystemService(AudioManager.class);
        put("audio.sample_rate", "java",
                () -> Integer.parseInt(manager.getProperty(AudioManager.PROPERTY_OUTPUT_SAMPLE_RATE)));
        put("audio.volumes", "java", () -> new JSONObject()
                .put("voice_call", manager.getStreamVolume(AudioManager.STREAM_VOICE_CALL))
                .put("system", manager.getStreamVolume(AudioManager.STREAM_SYSTEM))
                .put("ring", manager.getStreamVolume(AudioManager.STREAM_RING))
                .put("music", manager.getStreamVolume(AudioManager.STREAM_MUSIC))
                .put("alarm", manager.getStreamVolume(AudioManager.STREAM_ALARM))
                .put("notification", manager.getStreamVolume(AudioManager.STREAM_NOTIFICATION)));
        put("audio.is_headset_plugged", "java", manager::isWiredHeadsetOn);
        put("codecs", "java", () -> {
            JSONArray all = new JSONArray();
            for (MediaCodecInfo one : new MediaCodecList(MediaCodecList.ALL_CODECS).getCodecInfos()) {
                all.put(new JSONObject().put("name", one.getName()).put("is_encoder", one.isEncoder())
                        .put("is_hardware", one.isHardwareAccelerated())
                        .put("types", list(Arrays.asList(one.getSupportedTypes()))));
            }
            return all;
        });
    }

    private void packages() throws JSONException {
        PackageManager manager = app.getPackageManager();
        put("features", "java", () -> {
            JSONObject all = new JSONObject();
            for (FeatureInfo one : manager.getSystemAvailableFeatures()) {
                if (one.name != null) {
                    all.put(one.name, one.version == 0 ? (Object) true : (Object) one.version);
                }
            }
            return all;
        });
        put("apps", "java", () -> {
            JSONArray all = new JSONArray();
            for (PackageInfo one : manager.getInstalledPackages(0)) {
                all.put(new JSONObject().put("package", one.packageName)
                        .put("name", "" + manager.getApplicationLabel(one.applicationInfo))
                        .put("version_name", one.versionName).put("version_code", one.getLongVersionCode())
                        .put("is_system", (one.applicationInfo.flags & ApplicationInfo.FLAG_SYSTEM) != 0)
                        .put("installed_at", one.firstInstallTime).put("updated_at", one.lastUpdateTime));
            }
            return all;
        });
    }

    private void region() throws JSONException {
        Configuration now = app.getResources().getConfiguration();
        put("region.locale", "java", () -> Locale.getDefault().toLanguageTag());
        put("region.locale", "resources", () -> now.getLocales().get(0).toLanguageTag());
        put("region.time_zone", "java", () -> TimeZone.getDefault().getID());
        put("region.time_zone", "getprop", () -> run("getprop", "persist.sys.timezone"));
        put("region.is_24_hour", "java", () -> DateFormat.is24HourFormat(app));
        put("region.font_scale", "resources", () -> now.fontScale);
        put("clock.started_at", "java", () -> System.currentTimeMillis() - SystemClock.elapsedRealtime());
        put("clock.started_at", "file",
                () -> System.currentTimeMillis() - (long) (Double.parseDouble(read("/proc/uptime").split(" ")[0]) * 1000));
    }

    private static Location last(LocationManager manager, String provider) {
        return manager.getLastKnownLocation(provider);
    }

    private int size(String name) {
        return app.getResources().getDimensionPixelSize(app.getResources().getIdentifier(name, "dimen", "android"));
    }

    private static JSONArray list(Collection<String> values) {
        return new JSONArray(values);
    }

    private static JSONArray floats(float[] values) throws JSONException {
        JSONArray all = new JSONArray();
        for (float value : values) {
            all.put(value);
        }
        return all;
    }

    private static String read(String path) throws Exception {
        return new String(Files.readAllBytes(new File(path).toPath()), StandardCharsets.UTF_8).trim();
    }

    private static String run(String... command) throws Exception {
        Process process = new ProcessBuilder(command).redirectErrorStream(true).start();
        StringBuilder out = new StringBuilder();
        try (BufferedReader reader = new BufferedReader(new InputStreamReader(process.getInputStream()))) {
            for (String line = reader.readLine(); line != null; line = reader.readLine()) {
                out.append(line).append('\n');
            }
        }
        process.waitFor();
        return out.toString().trim();
    }
}
