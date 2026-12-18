package cc.groova.android.poc;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;

/** A local binding keeps the signed URL out of service intents and saved state. */
final class PlaybackConnection implements ServiceConnection {
    private final Context app;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Intent intent;
    private boolean closed;

    // Each play has its own snapshot, so even a late decoder callback can't
    // end the next song. The worker never waits for the main or decoder looper.
    private Track current;
    private String title = "", subtitle = "";

    static final class Track {
        String title, subtitle; // Only the main thread updates or displays these after construction.
        final GroovaSource source;
        volatile String state = "loading";

        Track(String title, String subtitle, String url, long length) {
            this.title = title;
            this.subtitle = subtitle;
            source = new GroovaSource(url, length);
        }
    }

    // Main thread only, including the ServiceConnection callbacks.
    private PlaybackService service;
    private Track pending;
    private boolean bound, wanted;
    private final Runnable bindingTimeout = this::disconnected;

    PlaybackConnection(Context app) {
        this.app = app;
        intent = new Intent(app, PlaybackService.class);
    }

    synchronized String command(String action, String value, String extra) {
        if (closed) return "failed";
        switch (action) {
            case "stop":
                current = null;
                title = subtitle = "";
                // Start while the playback request is user-initiated, before
                // resolution can outlive the visible activity.
                main.post(() -> select(null));
                break;
            case "metadata":
                title = value;
                subtitle = extra;
                Track updated = current;
                if (updated != null) main.post(() -> {
                    updated.title = value;
                    updated.subtitle = extra;
                    if (service != null) service.refreshMetadata(updated);
                });
                break;
            case "play":
                Track song = new Track(title, subtitle, value, Long.parseLong(extra));
                current = song;
                main.post(() -> select(song));
                break;
            case "state": return current == null ? "loading" : current.state;
            case "toggle": main.post(() -> { if (service != null) service.toggle(); }); break;
            case "seek":
                long ms = Long.parseLong(value);
                main.post(() -> { if (service != null) service.seek(ms); });
                break;
            case "finish":
                current = null;
                main.post(this::finish);
                break;
            default: throw new IllegalArgumentException();
        }
        return null;
    }

    private void select(Track song) {
        if (closed) return;
        wanted = true;
        pending = song;
        if (service != null) {
            service.load(song);
        } else if (!bound) {
            try {
                if (app.startForegroundService(intent) != null) {
                    bound = app.bindService(intent, this, Context.BIND_AUTO_CREATE);
                    if (bound) {
                        main.postDelayed(bindingTimeout, 5_000);
                        return;
                    }
                    app.unbindService(this);
                }
            } catch (IllegalStateException | SecurityException denied) {
                // Android can restrict foreground services when already hidden.
            }
            disconnected();
        }
    }

    @Override public void onServiceConnected(ComponentName name, IBinder binder) {
        main.removeCallbacks(bindingTimeout);
        service = ((PlaybackService.LocalBinder) binder).service();
        if (!wanted || !service.ready()) disconnected();
        else service.load(pending);
    }

    @Override public void onServiceDisconnected(ComponentName name) { disconnected(); }
    @Override public void onBindingDied(ComponentName name) { disconnected(); }
    @Override public void onNullBinding(ComponentName name) { disconnected(); }

    private void disconnected() {
        main.removeCallbacks(bindingTimeout);
        if (pending != null) pending.state = "failed";
        pending = null;
        service = null;
        if (bound) app.unbindService(this);
        bound = false;
        app.stopService(intent);
    }

    private void finish() {
        wanted = false;
        pending = null;
        // If still binding, let the service promote itself before stopping it.
        if (service != null) disconnected();
    }

    synchronized void close() {
        closed = true;
        current = null;
        main.removeCallbacksAndMessages(null);
        finish();
        if (bound) main.postDelayed(bindingTimeout, 5_000);
    }
}
