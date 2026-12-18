package ru.nexys.ymrust;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.content.pm.ServiceInfo;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.media.MediaDescription;
import android.media.MediaMetadata;
import android.media.browse.MediaBrowser;
import android.media.session.MediaSession;
import android.media.session.PlaybackState;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.service.media.MediaBrowserService;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.List;

/**
 * Pure Android Framework MediaBrowserService + MediaSession bridge for Android Auto
 * and background/lock-screen audio controls.
 *
 * Zero Gradle, zero Kotlin, zero AndroidX/Jetpack — compiled directly with javac + d8
 * against android.jar and backed by Rust JNI exports in libmakepad.so.
 */
public class YmAutoMediaService extends MediaBrowserService {
    private static final String TAG = "YmAutoMediaService";
    private static final String ROOT_ID = "root";
    private static final String CHANNEL_ID = "ym_rust_playback";
    private static final int NOTIF_ID = 7401;
    private static final String ACTION_TOGGLE_DISLIKE = "ru.nexys.ymrust.ACTION_TOGGLE_DISLIKE";
    private static final String ACTION_TOGGLE_LIKE = "ru.nexys.ymrust.ACTION_TOGGLE_LIKE";

    static {
        System.loadLibrary("makepad");
    }

    public static native void nativeInitHeadless(android.content.Context appContext, String dataDir);
    public static native String nativeGetBrowseChildren(String parentId);
    public static native String nativeGetPlaybackState();
    public static native void nativePlayMediaId(String mediaId);
    public static native void nativeSearchAndPlay(String query);
    public static native void nativeMediaAction(String action, long arg);

    private MediaSession session;
    private Handler handler;
    private boolean foregroundStarted = false;
    private String lastTrackId = "";
    private String lastArtPath = "";
    private Bitmap cachedArt = null;

    private final String commandAction = "ru.nexys.ymrust.media." + java.util.UUID.randomUUID();
    private AudioManager audio;
    private AudioFocusRequest focus;
    private boolean focused;
    private boolean resumeOnGain;
    private boolean stopped;
    private int shownState = -1;
    private int lastDuration = -1;
    private int lastPbState = -1;
    private long lastPosMs = -1L;
    private float lastSpeed = -1.0f;
    private long lastActions = -1L;
    private boolean lastIsLiked = false;
    private boolean lastIsDisliked = false;
    private long prepareUntil;

    private final BroadcastReceiver receiver = new BroadcastReceiver() {
        @Override public void onReceive(Context context, Intent intent) {
            if (AudioManager.ACTION_AUDIO_BECOMING_NOISY.equals(intent.getAction())) {
                if (focused || resumeOnGain) pauseByUser();
            } else if (commandAction.equals(intent.getAction())) {
                String cmd = intent.getStringExtra("command");
                if ("play".equals(cmd)) playByUser();
                else if ("pause".equals(cmd)) pauseByUser();
                else if ("prev".equals(cmd) || "next".equals(cmd)
                        || "toggle_like".equals(cmd) || "toggle_dislike".equals(cmd)) {
                    nativeMediaAction(cmd, 0);
                }
            }
        }
    };

    private void pauseByUser() {
        resumeOnGain = false;
        nativeMediaAction("pause", 0);
        releaseFocus();
    }

    private void playByUser() {
        stopped = false;
        resumeOnGain = false;
        nativeMediaAction("play", 0);
    }

    private void onFocusChange(int change) {
        if (change == AudioManager.AUDIOFOCUS_GAIN) {
            focused = true;
            if (resumeOnGain) playByUser();
        } else if (change == AudioManager.AUDIOFOCUS_LOSS ||
                   change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT ||
                   change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK) {
            boolean wasPlaying = focused && shownState == PlaybackState.STATE_PLAYING;
            focused = false;
            resumeOnGain = change != AudioManager.AUDIOFOCUS_LOSS && (resumeOnGain || wasPlaying);
            if (wasPlaying) nativeMediaAction("pause", 0);
            if (!resumeOnGain) releaseFocus();
        }
    }

    private void releaseFocus() {
        if (focus != null && audio != null) audio.abandonAudioFocusRequest(focus);
        focused = false;
        resumeOnGain = false;
    }

    @Override public int onStartCommand(Intent intent, int flags, int startId) {
        // Commands only come from the MediaSession or our private receiver.
        stopped = false;
        prepareUntil = android.os.SystemClock.elapsedRealtime() + 5000;
        syncPlaybackState();
        return START_NOT_STICKY;
    }

    private final Runnable syncLoop = new Runnable() {
        @Override
        public void run() {
            syncPlaybackState();
            if (handler != null) {
                handler.postDelayed(this, 500);
            }
        }
    };

    @Override
    public void onCreate() {
        super.onCreate();
        try {
            nativeInitHeadless(getApplicationContext(), getFilesDir().getAbsolutePath());
        } catch (Throwable t) {
            Log.e(TAG, "nativeInitHeadless failed", t);
        }

        createNotificationChannel();
        audio = getSystemService(AudioManager.class);
        AudioAttributes attrs = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build();
        focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(attrs).setOnAudioFocusChangeListener(this::onFocusChange)
                .setWillPauseWhenDucked(true).build();
        IntentFilter filter = new IntentFilter(commandAction);
        filter.addAction(AudioManager.ACTION_AUDIO_BECOMING_NOISY);
        if (Build.VERSION.SDK_INT >= 33) registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED);
        else registerReceiver(receiver, filter);

        session = new MediaSession(this, "Noctune");
        session.setPlaybackToLocal(attrs);
        session.setFlags(
                MediaSession.FLAG_HANDLES_MEDIA_BUTTONS
                        | MediaSession.FLAG_HANDLES_TRANSPORT_CONTROLS
        );
        session.setCallback(new MediaSession.Callback() {
            @Override
            public void onPlay() {
                playByUser();
            }

            @Override
            public void onPause() {
                pauseByUser();
            }

            @Override
            public void onStop() {
                stopped = true;
                nativeMediaAction("stop", 0);
                releaseFocus();
                stopForegroundCompat();
                stopSelf();
            }

            @Override
            public void onSkipToNext() {
                nativeMediaAction("next", 0);
                syncPlaybackState();
            }

            @Override
            public void onSkipToPrevious() {
                nativeMediaAction("prev", 0);
                syncPlaybackState();
            }

            @Override
            public void onSeekTo(long pos) {
                nativeMediaAction("seek", pos);
                syncPlaybackState();
            }

            @Override
            public void onPlayFromMediaId(String mediaId, Bundle extras) {
                if (mediaId != null && !mediaId.isEmpty()) {
                    stopped = false;
                    nativePlayMediaId(mediaId);
                    syncPlaybackState();
                }
            }

            @Override
            public void onPlayFromSearch(String query, Bundle extras) {
                stopped = false;
                nativeSearchAndPlay(query != null ? query : "");
                syncPlaybackState();
            }

            @Override
            public void onCustomAction(String action, Bundle extras) {
                if (ACTION_TOGGLE_LIKE.equals(action) || ACTION_TOGGLE_DISLIKE.equals(action)) {
                    nativeMediaAction(ACTION_TOGGLE_LIKE.equals(action) ? "toggle_like" : "toggle_dislike", 0);
                    syncPlaybackState();
                }
            }
        });
        session.setActive(true);
        setSessionToken(session.getSessionToken());

        handler = new Handler(Looper.getMainLooper());
        handler.post(syncLoop);
    }

    @Override
    public void onDestroy() {
        unregisterReceiver(receiver);
        releaseFocus();
        if (handler != null) {
            handler.removeCallbacks(syncLoop);
        }
        if (session != null) {
            session.setActive(false);
            session.release();
        }
        stopForegroundCompat();
        super.onDestroy();
    }

    @Override
    public BrowserRoot onGetRoot(String clientPackageName, int clientUid, Bundle rootHints) {
        Bundle extras = new Bundle();
        extras.putBoolean("android.media.browse.SEARCH_SUPPORTED", true);
        extras.putInt("android.media.browse.CONTENT_STYLE_BROWSABLE_HINT", 1);
        extras.putInt("android.media.browse.CONTENT_STYLE_PLAYABLE_HINT", 1);
        return new BrowserRoot(ROOT_ID, extras);
    }

    @Override
    public void onLoadChildren(String parentId, Result<List<MediaBrowser.MediaItem>> result) {
        List<MediaBrowser.MediaItem> out = new ArrayList<>();
        try {
            String json = nativeGetBrowseChildren(parentId != null ? parentId : ROOT_ID);
            if (json != null && !json.isEmpty()) {
                JSONArray arr = new JSONArray(json);
                for (int i = 0; i < arr.length(); i++) {
                    JSONObject obj = arr.getJSONObject(i);
                    String id = obj.optString("id", "");
                    String title = obj.optString("title", "");
                    String subtitle = obj.optString("subtitle", "");
                    String artUrl = obj.optString("art_url", "");
                    boolean browsable = obj.optBoolean("browsable", false);
                    boolean playable = obj.optBoolean("playable", false);

                    MediaDescription.Builder desc = new MediaDescription.Builder()
                            .setMediaId(id)
                            .setTitle(title)
                            .setSubtitle(subtitle);
                    if (!artUrl.isEmpty()) {
                        desc.setIconUri(Uri.parse(artUrl));
                    }
                    int flags = 0;
                    if (browsable) flags |= MediaBrowser.MediaItem.FLAG_BROWSABLE;
                    if (playable) flags |= MediaBrowser.MediaItem.FLAG_PLAYABLE;
                    out.add(new MediaBrowser.MediaItem(desc.build(), flags));
                }
            }
        } catch (Throwable t) {
            Log.e(TAG, "onLoadChildren error for " + parentId, t);
        }
        result.sendResult(out);
    }

    private void syncPlaybackState() {
        if (session == null) return;
        try {
            String json = nativeGetPlaybackState();
            if (json == null || json.isEmpty()) return;
            JSONObject st = new JSONObject(json);

            String stateStr = st.optString("state", "stopped");
            String trackId = st.optString("track_id", "");
            String title = st.optString("title", "");
            String artist = st.optString("artist", "");
            String album = st.optString("album", "");
            String artUrl = st.optString("art_url", "");
            long posMs = st.optLong("position_ms", 0L);
            long durMs = st.optLong("duration_ms", 0L);
            boolean isLiked = st.optBoolean("is_liked", false);
            boolean isDisliked = st.optBoolean("is_disliked", false);
            boolean ratingChanged = isLiked != lastIsLiked || isDisliked != lastIsDisliked;

            int pbState;
            float speed = 0.0f;
            if ("playing".equals(stateStr)) {
                pbState = PlaybackState.STATE_PLAYING;
                speed = (float) st.optDouble("speed", 1.0);
            } else if ("paused".equals(stateStr)) {
                pbState = PlaybackState.STATE_PAUSED;
            } else if ("buffering".equals(stateStr)) {
                pbState = PlaybackState.STATE_BUFFERING;
            } else {
                pbState = PlaybackState.STATE_STOPPED;
            }

            long actions = PlaybackState.ACTION_PLAY
                    | PlaybackState.ACTION_PAUSE
                    | PlaybackState.ACTION_PLAY_PAUSE
                    | PlaybackState.ACTION_STOP
                    | (st.optBoolean("can_next") ? PlaybackState.ACTION_SKIP_TO_NEXT : 0L)
                    | (st.optBoolean("can_prev") ? PlaybackState.ACTION_SKIP_TO_PREVIOUS : 0L)
                    | (durMs > 0 ? PlaybackState.ACTION_SEEK_TO : 0L)
                    | PlaybackState.ACTION_PLAY_FROM_MEDIA_ID
                    | PlaybackState.ACTION_PLAY_FROM_SEARCH;

            if (pbState != lastPbState
                    || posMs != lastPosMs
                    || Float.compare(speed, lastSpeed) != 0
                    || actions != lastActions
                    || ratingChanged) {
                lastPbState = pbState;
                lastPosMs = posMs;
                lastSpeed = speed;
                lastActions = actions;
                lastIsLiked = isLiked;
                lastIsDisliked = isDisliked;

                PlaybackState.Builder pb = new PlaybackState.Builder()
                        .setActions(actions)
                        .setState(pbState, posMs, speed);

                pb.addCustomAction(new PlaybackState.CustomAction.Builder(
                        ACTION_TOGGLE_LIKE,
                        isLiked ? "Убрать лайк" : "Нравится",
                        isLiked ? android.R.drawable.btn_star_big_on : android.R.drawable.btn_star_big_off
                ).build());

                pb.addCustomAction(new PlaybackState.CustomAction.Builder(
                        ACTION_TOGGLE_DISLIKE,
                        isDisliked ? "Убрать дизлайк" : "Не нравится",
                        isDisliked ? android.R.drawable.ic_menu_revert : android.R.drawable.ic_delete
                ).build());
                session.setPlaybackState(pb.build());
            }

            boolean changed = !trackId.equals(lastTrackId) || !artUrl.equals(lastArtPath);
            if (!trackId.isEmpty() && (changed || durMs != lastDuration)) {
                lastDuration = (int) durMs;
                lastTrackId = trackId;
                lastArtPath = artUrl;
                if (changed) cachedArt = loadLocalArt(artUrl);

                MediaMetadata.Builder md = new MediaMetadata.Builder()
                        .putString(MediaMetadata.METADATA_KEY_MEDIA_ID, trackId)
                        .putString(MediaMetadata.METADATA_KEY_TITLE, title)
                        .putString(MediaMetadata.METADATA_KEY_ARTIST, artist)
                        .putString(MediaMetadata.METADATA_KEY_ALBUM, album)
                        .putLong(MediaMetadata.METADATA_KEY_DURATION, durMs);
                if (!artUrl.isEmpty()) {
                    md.putString(MediaMetadata.METADATA_KEY_ALBUM_ART_URI, artUrl);
                }
                if (cachedArt != null) {
                    md.putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, cachedArt);
                }
                session.setMetadata(md.build());
            }

            if (stopped) return;
            boolean active = pbState == PlaybackState.STATE_PLAYING || pbState == PlaybackState.STATE_BUFFERING;
            if (active || (foregroundStarted && pbState == PlaybackState.STATE_PAUSED)) {
                prepareUntil = 0;
                if (!foregroundStarted || changed || ratingChanged || shownState != pbState) {
                    shownState = pbState;
                    updateForegroundNotification(title, artist);
                }
                if (active && !focused && !resumeOnGain) {
                    focused = audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
                    if (!focused) nativeMediaAction("pause", 0);
                } else if (!active && focused) {
                    releaseFocus();
                }
            } else if (android.os.SystemClock.elapsedRealtime() >= prepareUntil &&
                    (foregroundStarted || prepareUntil != 0)) {
                prepareUntil = 0;
                releaseFocus();
                stopForegroundCompat();
                stopSelf();
            }
        } catch (Throwable t) {
            Log.e(TAG, "syncPlaybackState failed", t);
        }
    }

    private Bitmap loadLocalArt(String artUrl) {
        if (artUrl == null || !artUrl.startsWith("file://")) return null;
        try {
            File f = new File(artUrl.substring("file://".length()));
            if (f.isFile()) {
                return BitmapFactory.decodeFile(f.getAbsolutePath());
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private void createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationChannel ch = new NotificationChannel(
                    CHANNEL_ID,
                    "Воспроизведение музыки",
                    NotificationManager.IMPORTANCE_LOW
            );
            ch.setShowBadge(false);
            NotificationManager nm = getSystemService(NotificationManager.class);
            if (nm != null) {
                nm.createNotificationChannel(ch);
            }
        }
    }

    private PendingIntent command(String cmd, int id) {
        Intent action = new Intent(commandAction).setPackage(getPackageName()).putExtra("command", cmd);
        return PendingIntent.getBroadcast(this, id, action, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private void updateForegroundNotification(String title, String artist) {
        Intent launch = getPackageManager().getLaunchIntentForPackage(getPackageName());
        int piFlags = Build.VERSION.SDK_INT >= 23
                ? PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE
                : PendingIntent.FLAG_UPDATE_CURRENT;
        PendingIntent contentIntent = launch != null
                ? PendingIntent.getActivity(this, 0, launch, piFlags)
                : null;

        Notification.Builder b = Build.VERSION.SDK_INT >= 26
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);
        b.setSmallIcon(android.R.drawable.ic_media_play)
                .setContentTitle(title.isEmpty() ? "Яндекс Музыка" : title)
                .setContentText(artist)
                .setOnlyAlertOnce(true)
                .setCategory(Notification.CATEGORY_TRANSPORT)
                .setVisibility(Notification.VISIBILITY_PUBLIC)
                .setOngoing(shownState != PlaybackState.STATE_PAUSED)
                .addAction(lastIsLiked ? android.R.drawable.btn_star_big_on : android.R.drawable.btn_star_big_off,
                        lastIsLiked ? "Убрать лайк" : "Нравится", command("toggle_like", 5))
                .addAction(android.R.drawable.ic_media_previous, "Назад", command("prev", 1));
        if (shownState == PlaybackState.STATE_PAUSED)
            b.addAction(android.R.drawable.ic_media_play, "Играть", command("play", 2));
        else b.addAction(android.R.drawable.ic_media_pause, "Пауза", command("pause", 3));
        b.addAction(android.R.drawable.ic_media_next, "Далее", command("next", 4))
                .addAction(lastIsDisliked ? android.R.drawable.ic_menu_revert : android.R.drawable.ic_delete,
                        lastIsDisliked ? "Убрать дизлайк" : "Не нравится", command("toggle_dislike", 6))
                .setStyle(new Notification.MediaStyle().setMediaSession(session.getSessionToken())
                        .setShowActionsInCompactView(1, 2, 3));
        if (cachedArt != null) {
            b.setLargeIcon(cachedArt);
        }
        if (contentIntent != null) {
            b.setContentIntent(contentIntent);
        }

        Notification notif = b.build();
        if (!foregroundStarted) {
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK);
            } else {
                startForeground(NOTIF_ID, notif);
            }
            foregroundStarted = true;
        } else {
            NotificationManager nm = getSystemService(NotificationManager.class);
            if (nm != null) {
                nm.notify(NOTIF_ID, notif);
            }
        }
    }

    private void stopForegroundCompat() {
        if (foregroundStarted) {
            stopForeground(true);
            foregroundStarted = false;
        }
    }
}
