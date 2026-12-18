package cc.groova.android.poc;

import android.app.AlertDialog;
import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaPlayer;
import android.net.Uri;
import android.net.nsd.NsdManager;
import android.net.nsd.NsdServiceInfo;
import android.os.Build;
import android.os.Bundle;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;

import java.io.IOException;
import java.util.concurrent.atomic.AtomicReference;

/** Android owns the keyboard, audio decoder, buffering, and audio focus. */
public final class GroovaActivity extends NativeActivity {
    private final AtomicReference<String> query = new AtomicReference<>();
    private volatile String snapshot = "idle";
    private volatile String safeArea;
    private NsdManager.RegistrationListener registration;
    // NativeActivity stops drawing when hidden, so the import worker must be
    // notified directly instead of waiting for another UI frame.
    static { System.loadLibrary("groova_android_poc"); }
    private static native void cancelImport();
    private MediaPlayer player;
    private AudioFocusRequest focus;
    private boolean prepared;
    private boolean visible;
    private final AudioAttributes attributes = new AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build();

    /** Called from the native thread. Never log the arguments: stream URLs are signed. */
    public String command(String action, String value, String extra) {
        switch (action) {
            case "insets": return safeArea;
            case "advertise": runOnUiThread(() -> advertise(value)); break;
            case "background": runOnUiThread(() -> moveTaskToBack(true)); break;
            case "query": return query.getAndSet(null);
            case "state":
                runOnUiThread(this::publish);
                return snapshot;
            case "search": runOnUiThread(() -> search(value, extra)); break;
            case "play":
                snapshot = "loading";
                runOnUiThread(() -> load(value));
                break;
            case "toggle": runOnUiThread(this::toggle); break;
            case "stop": runOnUiThread(() -> release("idle")); break;
            case "seek": runOnUiThread(() -> {
                if (prepared) player.seekTo(Integer.parseInt(value), MediaPlayer.SEEK_CLOSEST);
            }); break;
            case "open": runOnUiThread(() -> {
                if (!value.matches("[a-zA-Z0-9_-]{11}")) return;
                try {
                    startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse("https://music.youtube.com/watch?v=" + value)));
                } catch (ActivityNotFoundException ignored) { }
            }); break;
            default: throw new IllegalArgumentException();
        }
        return null;
    }

    // Advertise a generic receiver only while the import screen is open. The
    // code and the selected list never appear in a service name or TXT record.
    private void advertise(String port) {
        NsdManager nsd = getSystemService(NsdManager.class);
        if (nsd == null) return;
        if (registration != null) {
            try { nsd.unregisterService(registration); } catch (RuntimeException ignored) { }
            registration = null;
        }
        if (port.isEmpty()) return;
        if (!visible) {
            cancelImport();
            return;
        }
        NsdServiceInfo service = new NsdServiceInfo();
        service.setServiceName("Groova");
        service.setServiceType("_groova-link._tcp.");
        service.setPort(Integer.parseInt(port));
        registration = new NsdManager.RegistrationListener() {
            @Override public void onServiceRegistered(NsdServiceInfo info) { }
            @Override public void onServiceUnregistered(NsdServiceInfo info) { }
            @Override public void onRegistrationFailed(NsdServiceInfo info, int error) { }
            @Override public void onUnregistrationFailed(NsdServiceInfo info, int error) { }
        };
        try {
            nsd.registerService(service, NsdManager.PROTOCOL_DNS_SD, registration);
        } catch (RuntimeException ignored) {
            // Discovery is optional. The user can always enter the address manually.
            registration = null;
        }
    }

    private void search(String initial, String hint) {
        if (isFinishing() || isDestroyed()) return;
        EditText input = new EditText(this);
        input.setSingleLine(true);
        input.setHint(hint);
        input.setText(initial);
        input.selectAll();
        input.setImeOptions(EditorInfo.IME_ACTION_SEARCH);
        AlertDialog dialog = new AlertDialog.Builder(this)
                .setView(input)
                .setPositiveButton(android.R.string.search_go, (d, which) -> query.set(input.getText().toString()))
                .setNegativeButton(android.R.string.cancel, (d, which) -> query.set(""))
                .setOnCancelListener(d -> query.set(""))
                .create();
        input.setOnEditorActionListener((view, action, event) -> {
            if (action != EditorInfo.IME_ACTION_SEARCH) return false;
            query.set(input.getText().toString());
            dialog.dismiss();
            return true;
        });
        input.requestFocus();
        dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
        dialog.show();
    }

    private void load(String url) {
        release("loading");
        if (isDestroyed() || isFinishing()) return;
        MediaPlayer current = new MediaPlayer();
        player = current;
        current.setAudioAttributes(attributes);
        current.setOnPreparedListener(mp -> {
            if (mp != player) return;
            prepared = true;
            if (visible) resumeAudio(); else publish();
        });
        current.setOnCompletionListener(mp -> {
            if (mp == player) release("ended");
        });
        current.setOnErrorListener((mp, what, detail) -> {
            if (mp == player) release("failed");
            return true;
        });
        try {
            // The Context/Uri overload first tries a content resolver, which can log
            // the entire signed URL before it falls back to the network player.
            current.setDataSource(url);
            current.prepareAsync();
            getWindow().getDecorView().postDelayed(() -> {
                if (player == current && !prepared) release("failed");
            }, 30000);
        } catch (IOException | RuntimeException e) {
            release("failed");
        }
    }

    private void resumeAudio() {
        if (!prepared || !visible) return;
        MediaPlayer current = player;
        focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(attributes)
                .setOnAudioFocusChangeListener(change -> {
                    if (change < 0 && player == current) pauseAudio();
                }).build();
        if (getSystemService(AudioManager.class).requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
            player.start();
        } else {
            focus = null;
        }
        publish();
    }

    private void abandonFocus() {
        if (focus != null) getSystemService(AudioManager.class).abandonAudioFocusRequest(focus);
        focus = null;
    }

    private void pauseAudio() {
        if (prepared && player.isPlaying()) player.pause();
        abandonFocus();
        publish();
    }

    private void toggle() {
        if (!prepared) return;
        if (player.isPlaying()) pauseAudio(); else resumeAudio();
    }

    private void publish() {
        if (!prepared) return;
        snapshot = (player.isPlaying() ? "playing" : "paused") + ":" +
                Math.max(0, player.getCurrentPosition()) + ":" + Math.max(0, player.getDuration());
    }

    private void release(String state) {
        prepared = false;
        if (player != null) player.release();
        player = null;
        abandonFocus();
        snapshot = state;
    }

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (Build.VERSION.SDK_INT >= 35) {
            View content = findViewById(android.R.id.content);
            content.setOnApplyWindowInsetsListener((view, insets) -> {
                android.graphics.Insets bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                // NativeActivity renders into a full-window surface, outside the View's padding.
                safeArea = bars.left + ":" + bars.top + ":" + bars.right + ":" + bars.bottom;
                return insets;
            });
            content.requestApplyInsets();
        }
    }

    @Override protected void onStart() {
        super.onStart();
        visible = true;
    }

    @Override protected void onStop() {
        visible = false;
        cancelImport();
        advertise("");
        pauseAudio();
        super.onStop();
    }

    @Override protected void onDestroy() {
        release("idle");
        super.onDestroy();
    }
}
