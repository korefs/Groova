package cc.groova.android.poc;

import android.content.Context;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.media.MediaPlayer;
import android.media.session.PlaybackState;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.PowerManager;

import cc.groova.android.poc.PlaybackConnection.Track;

/** MediaPlayer, its callbacks, and audio focus live on the same looper. */
final class AudioDecoder {
    interface Listener {
        void update(Track song, int status, int position, int duration);
    }

    private final Context app;
    private final Listener listener;
    private final AudioManager audio;
    private final PowerManager.WakeLock transition;
    private final AudioAttributes attributes = new AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build();
    private final HandlerThread thread = new HandlerThread("Groova playback");
    private final Handler handler;
    private volatile Track selected;
    private Track track;
    private MediaPlayer player;
    private AudioFocusRequest focus;
    private boolean prepared, playing;
    private int duration;
    private final Runnable timeout = () -> release("failed");
    private final Runnable tick = () -> publish(false);

    AudioDecoder(Context app, Listener listener) {
        this.app = app;
        this.listener = listener;
        audio = app.getSystemService(AudioManager.class);
        // MediaPlayer only holds its wake lock while playing. Cover the gap
        // between completion, the Rust worker's next poll and preparation.
        transition = app.getSystemService(PowerManager.class)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Groova:TrackChange");
        transition.setReferenceCounted(false);
        thread.start();
        handler = new Handler(thread.getLooper());
    }

    void load(Track song) {
        selected = song;
        handler.post(() -> {
            if (song != selected) return;
            transition.acquire(60_000);
            release(null);
            if (song == null) return;
            track = song;
            try {
                player = new MediaPlayer();
                player.setAudioAttributes(attributes);
                player.setWakeMode(app, PowerManager.PARTIAL_WAKE_LOCK);
                player.setOnPreparedListener(mp -> {
                    if (!current(mp)) return;
                    handler.removeCallbacks(timeout);
                    prepared = true;
                    setPlaying(true);
                });
                player.setOnSeekCompleteListener(mp -> { if (current(mp)) publish(true); });
                player.setOnCompletionListener(mp -> { if (current(mp)) release("ended"); });
                player.setOnErrorListener((mp, what, detail) -> {
                    if (current(mp)) release("failed");
                    return true;
                });
                player.setDataSource(song.source);
                player.prepareAsync();
                handler.postDelayed(timeout, 30_000);
            } catch (RuntimeException error) {
                release("failed");
            }
        });
    }

    private boolean current(MediaPlayer mp) { return mp == player && track == selected; }

    void refreshMetadata() { handler.post(() -> publish(true)); }

    void toggle() {
        handler.post(() -> { if (prepared && track == selected) setPlaying(!playing); });
    }

    void seek(long ms) {
        handler.post(() -> {
            if (!prepared || track != selected) return;
            try {
                player.seekTo(Math.max(0, Math.min(ms, duration)), MediaPlayer.SEEK_CLOSEST);
            } catch (RuntimeException error) {
                release("failed");
            }
        });
    }

    private boolean requestFocus() {
        MediaPlayer owner = player;
        focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(attributes).setWillPauseWhenDucked(true)
                .setOnAudioFocusChangeListener(change -> {
                    if (change < 0 && current(owner) && playing) GroovaActivity.control("pause", 0);
                }, handler).build();
        if (audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return true;
        focus = null;
        return false;
    }

    private void abandonFocus() {
        if (focus != null) audio.abandonAudioFocusRequest(focus);
        focus = null;
    }

    private void setPlaying(boolean play) {
        try {
            duration = Math.max(0, player.getDuration());
            playing = play && requestFocus();
            if (playing) player.start();
            else if (!play) {
                player.pause();
                abandonFocus();
            }
            if (transition.isHeld()) transition.release();
            publish(true);
        } catch (RuntimeException error) {
            release("failed");
        }
    }

    private void publish(boolean changed) {
        handler.removeCallbacks(tick);
        if (!prepared || track != selected) return;
        try {
            int position = Math.max(0, player.getCurrentPosition());
            track.state = (playing ? "playing:" : "paused:") + position + ":" + duration;
            if (changed) listener.update(track, playing ? PlaybackState.STATE_PLAYING : PlaybackState.STATE_PAUSED,
                    position, duration);
            if (playing) handler.postDelayed(tick, 500);
        } catch (RuntimeException error) {
            release("failed");
        }
    }

    private void release(String state) {
        if (state != null) transition.acquire(5_000);
        handler.removeCallbacks(tick);
        handler.removeCallbacks(timeout);
        prepared = playing = false;
        abandonFocus();
        if (track != null) {
            track.source.close();
            if (state != null) track.state = state;
            track = null;
        }
        if (player != null) player.release();
        player = null;
    }

    void close() {
        selected = null;
        handler.post(() -> {
            release(null);
            if (transition.isHeld()) transition.release();
        });
        thread.quitSafely();
    }
}
