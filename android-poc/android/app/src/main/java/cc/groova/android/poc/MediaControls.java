package cc.groova.android.poc;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.graphics.drawable.Icon;
import android.media.MediaMetadata;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.os.Bundle;

import cc.groova.android.poc.PlaybackConnection.Track;

/** Android 13+ derives controls from the session; older versions use the notification actions. */
final class MediaControls {
    private static final String CHANNEL = "playback";
    private final Context context;
    private final MediaSession session;
    private final PendingIntent open;

    MediaControls(Context context) {
        this.context = context;
        context.getSystemService(NotificationManager.class).createNotificationChannel(
                new NotificationChannel(CHANNEL, context.getString(R.string.playback_channel),
                        NotificationManager.IMPORTANCE_LOW));
        open = PendingIntent.getActivity(context, 0, new Intent(context, GroovaActivity.class)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP), PendingIntent.FLAG_IMMUTABLE);
        session = new MediaSession(context, "Groova");
        session.setSessionActivity(open);
        session.setCallback(new MediaSession.Callback() {
            @Override public void onPlay() { GroovaActivity.control("resume", 0); }
            @Override public void onPause() { GroovaActivity.control("pause", 0); }
            @Override public void onSkipToPrevious() { GroovaActivity.control("previous", 0); }
            @Override public void onSkipToNext() { GroovaActivity.control("next", 0); }
            @Override public void onSeekTo(long ms) { GroovaActivity.control("seek", ms); }
            @Override public void onStop() { GroovaActivity.control("stop", 0); }
            @Override public void onCustomAction(String action, Bundle extras) {
                if ("stop".equals(action)) onStop();
            }
        });
        session.setActive(true);
    }

    private PendingIntent intent(String action) {
        return PendingIntent.getService(context, 0, new Intent(context, PlaybackService.class)
                .setAction(action), PendingIntent.FLAG_IMMUTABLE);
    }

    private Notification.Action button(String action, int label, int icon) {
        return new Notification.Action.Builder(Icon.createWithResource(context, icon),
                context.getString(label), intent(action)).build();
    }

    Notification update(Track song, int status, int position, int duration) {
        String title = song == null ? context.getString(R.string.playback_loading) : song.title;
        String subtitle = song == null ? "" : song.subtitle;
        boolean paused = status == PlaybackState.STATE_PAUSED;
        long actions = PlaybackState.ACTION_SKIP_TO_PREVIOUS | PlaybackState.ACTION_SKIP_TO_NEXT
                | PlaybackState.ACTION_PLAY_PAUSE | PlaybackState.ACTION_STOP
                | (paused ? PlaybackState.ACTION_PLAY : PlaybackState.ACTION_PAUSE);
        if (duration > 0) actions |= PlaybackState.ACTION_SEEK_TO;
        session.setMetadata(new MediaMetadata.Builder()
                .putString(MediaMetadata.METADATA_KEY_TITLE, title)
                .putString(MediaMetadata.METADATA_KEY_ARTIST, subtitle)
                .putLong(MediaMetadata.METADATA_KEY_DURATION, duration).build());
        session.setPlaybackState(new PlaybackState.Builder().setActions(actions)
                .addCustomAction("stop", context.getString(R.string.playback_stop), R.drawable.ic_stop)
                .setState(status, position, status == PlaybackState.STATE_PLAYING ? 1f : 0f).build());
        return new Notification.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.ic_playback).setContentTitle(title).setContentText(subtitle)
                .setContentIntent(open).setDeleteIntent(intent("stop"))
                .setOnlyAlertOnce(true).setOngoing(!paused).setShowWhen(false)
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .addAction(button("previous", R.string.playback_previous, android.R.drawable.ic_media_previous))
                .addAction(paused ? button("resume", R.string.playback_resume, android.R.drawable.ic_media_play)
                        : button("pause", R.string.playback_pause, android.R.drawable.ic_media_pause))
                .addAction(button("next", R.string.playback_next, android.R.drawable.ic_media_next))
                .addAction(button("stop", R.string.playback_stop, R.drawable.ic_stop))
                .setStyle(new Notification.MediaStyle().setMediaSession(session.getSessionToken())
                        .setShowActionsInCompactView(0, 1, 2)).build();
    }

    void release() {
        session.setCallback(null);
        session.release();
    }
}
