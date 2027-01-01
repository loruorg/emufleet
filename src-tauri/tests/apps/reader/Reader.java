package com.emufleet.reader;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.widget.TextView;

import org.json.JSONObject;

import java.io.File;
import java.nio.file.Files;

/**
 * Reads the phone as an app reads it, and writes what it got into {@code facts.json} in its folder of the shared storage: for the path of each
 * value, one answer for each way to ask. It reads again when that file is gone.
 */
public final class Reader extends Activity {
    private volatile WindowInsets insets;

    @Override
    public void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().getAttributes().layoutInDisplayCutoutMode =
                WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
        getWindow().setDecorFitsSystemWindows(false);
        TextView text = new TextView(this);
        text.setText("Reader");
        setContentView(text);
        View root = getWindow().getDecorView();
        root.setOnApplyWindowInsetsListener((view, now) -> {
            insets = now;
            return view.onApplyWindowInsets(now);
        });
        Thread reader = new Thread(this::readAlways, "reader");
        reader.setDaemon(true);
        reader.start();
    }

    private void readAlways() {
        File out = new File(getExternalFilesDir(null), "facts.json");
        File part = new File(getExternalFilesDir(null), "facts.part");
        try {
            while (!isDestroyed()) {
                // A new language makes a new activity while the thread of the old one can still read.
                synchronized (Reader.class) {
                    if (!out.exists() && insets != null && !isDestroyed()) {
                        JSONObject facts = new Facts(this, insets).all();
                        Files.write(part.toPath(), facts.toString().getBytes("UTF-8"));
                        if (!part.renameTo(out)) {
                            throw new IllegalStateException("facts.json cannot be written");
                        }
                    }
                }
                Thread.sleep(100);
            }
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }
}
