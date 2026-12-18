package cc.groova.android.poc;

import android.app.AlertDialog;
import android.app.NativeActivity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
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

import java.util.concurrent.atomic.AtomicReference;

/** Bridge from the native UI and queue worker to Android. */
public final class GroovaActivity extends NativeActivity {
    private final AtomicReference<String> query = new AtomicReference<>();
    private final AudioImport documents = new AudioImport();
    private volatile PlaybackConnection playback;
    private volatile String safeArea;
    private NsdManager.RegistrationListener registration;
    private boolean visible;
    private YouTubePlayer youtube;
    private String closeLabel;
    private String retryLabel;
    private String submitLabel;
    private String cancelLabel;

    // NativeActivity stops drawing when hidden. Neither imports nor media
    // controls can depend on the next UI frame.
    static { System.loadLibrary("groova_android_poc"); }
    private static native void cancelImport();
    static native void control(String action, long value);

    @Override protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode == AudioImport.REQUEST) documents.receive(this, resultCode, data);
    }

    /** Called from the native thread. Never log the arguments: stream URLs are signed. */
    public String command(String action, String value, String extra) {
        switch (action) {
            case "insets": return safeArea;
            case "languages": return getResources().getConfiguration().getLocales().toLanguageTags();
            case "pairing": return Pairing.command(this, value, extra);
            case "advertise": runOnUiThread(() -> advertise(value)); break;
            case "background": runOnUiThread(() -> moveTaskToBack(true)); break;
            case "query": return query.getAndSet(null);
            case "pick": runOnUiThread(() -> documents.pick(this, value.equals("playlist"))); break;
            case "picked": return documents.take();
            case "labels": runOnUiThread(() -> {
                submitLabel = value;
                cancelLabel = extra;
            }); break;
            case "name":
            case "search": runOnUiThread(() -> prompt(value, extra, action.equals("name"))); break;
            case "stop": case "metadata": case "play": case "state":
            case "toggle": case "seek": case "finish":
                return playback.command(action, value, extra);
            case "youtubeLabels": runOnUiThread(() -> {
                closeLabel = value;
                retryLabel = extra;
            }); break;
            case "youtube": runOnUiThread(() -> {
                if (!visible || isFinishing() || isDestroyed() || youtube != null || !value.matches("[a-zA-Z0-9_-]{11}")) return;
                try {
                    YouTubePlayer player = new YouTubePlayer(this, value, closeLabel, retryLabel);
                    player.setOnDismissListener(dialog -> youtube = null);
                    youtube = player;
                    player.show();
                } catch (RuntimeException unavailable) {
                    // A device may have no working system WebView provider.
                    youtube = null;
                    command("open", value, "");
                }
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

    private void prompt(String initial, String hint, boolean saving) {
        if (isFinishing() || isDestroyed()) return;
        EditText input = new EditText(this);
        input.setSingleLine(true);
        input.setHint(hint);
        input.setText(initial);
        input.selectAll();
        int submit = saving ? EditorInfo.IME_ACTION_DONE : EditorInfo.IME_ACTION_SEARCH;
        input.setImeOptions(submit);
        AlertDialog dialog = new AlertDialog.Builder(this)
                .setView(input)
                .setPositiveButton(submitLabel, (d, which) -> query.set(input.getText().toString()))
                .setNegativeButton(cancelLabel, (d, which) -> query.set(""))
                .setOnCancelListener(d -> query.set(""))
                .create();
        input.setOnEditorActionListener((view, action, event) -> {
            if (action != submit) return false;
            query.set(input.getText().toString());
            dialog.dismiss();
            return true;
        });
        input.requestFocus();
        dialog.getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
        dialog.show();
    }

    @Override protected void onCreate(Bundle state) {
        playback = new PlaybackConnection(getApplicationContext());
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
        if (youtube != null) youtube.dismiss();
        cancelImport();
        advertise("");
        super.onStop();
    }

    @Override protected void onDestroy() {
        playback.close();
        super.onDestroy();
    }
}
