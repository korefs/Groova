package cc.groova.android.poc;

import android.annotation.SuppressLint;
import android.app.NotificationManager;
import android.app.Service;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.media.AudioManager;
import android.media.session.PlaybackState;
import android.os.Binder;
import android.os.Build;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;

import cc.groova.android.poc.PlaybackConnection.Track;

/** One foreground session for the lifetime of the playing queue, not per song. */
public final class PlaybackService extends Service {
    private static final int NOTIFICATION = 1;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final BroadcastReceiver unplugged = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction())) {
                GroovaActivity.control("pause", 0);
            }
        }
    };
    private MediaControls controls;
    private AudioDecoder decoder;
    private Track selected;
    private boolean started;

    final class LocalBinder extends Binder {
        PlaybackService service() { return PlaybackService.this; }
    }

    @Override public IBinder onBind(Intent intent) { return new LocalBinder(); }

    @Override public void onCreate() {
        super.onCreate();
        controls = new MediaControls(this);
        try {
            startForeground(NOTIFICATION, controls.update(null, PlaybackState.STATE_BUFFERING, 0, 0));
        } catch (IllegalStateException | SecurityException denied) {
            stopSelf();
            return;
        }
        IntentFilter filter = new IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY);
        if (Build.VERSION.SDK_INT >= 33) registerReceiver(unplugged, filter, RECEIVER_NOT_EXPORTED);
        else registerReceiver(unplugged, filter);
        decoder = new AudioDecoder(getApplicationContext(), this::update);
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent == null ? null : intent.getAction();
        if (action == null && ready()) started = true;
        else if (started) GroovaActivity.control(action, 0);
        else stopSelf(startId); // A stale notification must not restart playback.
        return START_NOT_STICKY;
    }

    boolean ready() { return decoder != null; }

    void load(Track song) {
        if (selected != null) selected.source.close();
        selected = song;
        decoder.load(song);
        show(song, PlaybackState.STATE_BUFFERING, 0, 0);
    }

    void refreshMetadata(Track song) {
        if (ready() && song == selected) decoder.refreshMetadata();
    }

    void toggle() { decoder.toggle(); }
    void seek(long ms) { decoder.seek(ms); }

    private void update(Track song, int status, int position, int duration) {
        main.post(() -> {
            if (ready() && song == selected) show(song, status, position, duration);
        });
    }

    @SuppressLint("MissingPermission") // MediaSession notifications are exempt from POST_NOTIFICATIONS.
    private void show(Track song, int status, int position, int duration) {
        getSystemService(NotificationManager.class).notify(NOTIFICATION,
                controls.update(song, status, position, duration));
    }

    @Override public void onDestroy() {
        if (ready()) {
            unregisterReceiver(unplugged);
            if (selected != null) selected.source.close();
            decoder.close();
            decoder = null;
        }
        main.removeCallbacksAndMessages(null);
        controls.release();
        stopForeground(STOP_FOREGROUND_REMOVE);
        super.onDestroy();
    }
}
