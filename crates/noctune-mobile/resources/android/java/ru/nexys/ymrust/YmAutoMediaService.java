package ru.nexys.ymrust;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.ComponentCallbacks2;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.res.Configuration;
import android.media.AudioAttributes;
import android.media.AudioDeviceCallback;
import android.media.AudioDeviceInfo;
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
    public static native void nativeServiceDestroyed();
    public static native void nativeTrimMemory(int level);
    public static native String nativeGetBrowseChildren(String parentId);
    public static native String nativeGetPlaybackState();
    public static native void nativePlayMediaId(String mediaId);
    public static native void nativeSearchAndPlay(String query);
    public static native void nativeMediaAction(String action, long arg);

    private static volatile YmAutoMediaService activeInstance = null;
    private static boolean appTrimRegistered = false;
    private static final ComponentCallbacks2 APP_TRIM_CALLBACK = new ComponentCallbacks2() {
        @Override
        public void onTrimMemory(int level) {
            try {
                nativeTrimMemory(level);
            } catch (Throwable ignored) {}
        }

        @Override
        public void onConfigurationChanged(Configuration newConfig) {}

        @Override
        public void onLowMemory() {
            try {
                nativeTrimMemory(TRIM_MEMORY_COMPLETE);
            } catch (Throwable ignored) {}
        }
    };

    public static void notifyStateChanged() {
        YmAutoMediaService inst = activeInstance;
        if (inst != null && inst.handler != null) {
            inst.handler.post(inst::syncPlaybackState);
        }
    }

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
    private boolean userPausedPending;
    private long userPauseGraceUntilMs;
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
                // Always pause unconditionally to prevent speaker blast if focus wasn't granted yet
                pauseByUser();
            } else if (commandAction.equals(intent.getAction())) {
                String cmd = intent.getStringExtra("command");
                if ("play".equals(cmd)) playByUser();
                else if ("pause".equals(cmd)) pauseByUser();
                else if ("prev".equals(cmd) || "next".equals(cmd)
                        || "toggle_like".equals(cmd) || "toggle_dislike".equals(cmd)) {
                    nativeMediaAction(cmd, 0);
                    scheduleSyncSoon();
                }
            }
        }
    };

    private static boolean isExternalPlaybackSink(AudioDeviceInfo info) {
        if (info == null || !info.isSink()) {
            return false;
        }
        int type = info.getType();
        return type == AudioDeviceInfo.TYPE_WIRED_HEADSET
                || type == AudioDeviceInfo.TYPE_WIRED_HEADPHONES
                || type == AudioDeviceInfo.TYPE_USB_DEVICE
                || type == AudioDeviceInfo.TYPE_USB_HEADSET
                || type == AudioDeviceInfo.TYPE_BLUETOOTH_A2DP
                || type == AudioDeviceInfo.TYPE_BLUETOOTH_SCO
                || type == AudioDeviceInfo.TYPE_HEARING_AID
                || type == AudioDeviceInfo.TYPE_BLE_HEADSET
                || type == AudioDeviceInfo.TYPE_BLE_SPEAKER;
    }

    private final AudioDeviceCallback audioDeviceCallback = new AudioDeviceCallback() {
        @Override
        public void onAudioDevicesRemoved(AudioDeviceInfo[] removedDevices) {
            if (removedDevices == null) return;
            for (AudioDeviceInfo dev : removedDevices) {
                if (isExternalPlaybackSink(dev)) {
                    pauseByUser();
                    break;
                }
            }
        }
    };

    private void scheduleSyncSoon() {
        if (handler != null) {
            handler.removeCallbacks(syncLoop);
            handler.postDelayed(syncLoop, 120);
        }
    }

    private void pauseByUser() {
        resumeOnGain = false;
        prepareUntil = 0;
        userPausedPending = true;
        userPauseGraceUntilMs = android.os.SystemClock.elapsedRealtime() + 3000;
        nativeMediaAction("pause", 0);
        releaseFocus();
        scheduleSyncSoon();
    }

    private void playByUser() {
        stopped = false;
        resumeOnGain = false;
        userPausedPending = false;
        userPauseGraceUntilMs = 0L;
        prepareUntil = android.os.SystemClock.elapsedRealtime() + 5000;
        nativeMediaAction("play", 0);
        scheduleSyncSoon();
    }

    private void onFocusChange(int change) {
        if (change == AudioManager.AUDIOFOCUS_GAIN) {
            focused = true;
            if (resumeOnGain) playByUser();
        } else if (change == AudioManager.AUDIOFOCUS_LOSS ||
                   change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT ||
                   change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK) {
            boolean wasPlaying = focused && (shownState == PlaybackState.STATE_PLAYING
                    || lastPbState == PlaybackState.STATE_PLAYING
                    || lastPbState == PlaybackState.STATE_BUFFERING);
            focused = false;
            resumeOnGain = change != AudioManager.AUDIOFOCUS_LOSS && (resumeOnGain || wasPlaying);
            if (wasPlaying) {
                nativeMediaAction("pause", 0);
                scheduleSyncSoon();
            }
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
        }
    };

    @Override
    public void onCreate() {
        super.onCreate();
        activeInstance = this;
        try {
            nativeInitHeadless(getApplicationContext(), getFilesDir().getAbsolutePath());
        } catch (Throwable t) {
            Log.e(TAG, "nativeInitHeadless failed", t);
        }

        if (!appTrimRegistered) {
            Context appCtx = getApplicationContext();
            if (appCtx != null) {
                appCtx.registerComponentCallbacks(APP_TRIM_CALLBACK);
                appTrimRegistered = true;
            }
        }

        handler = new Handler(Looper.getMainLooper());
        createNotificationChannel();
        audio = getSystemService(AudioManager.class);
        AudioAttributes attrs = new AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build();
        focus = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                .setAudioAttributes(attrs).setOnAudioFocusChangeListener(this::onFocusChange)
                .setWillPauseWhenDucked(true).build();
        if (audio != null) {
            audio.registerAudioDeviceCallback(audioDeviceCallback, handler);
        }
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
                userPausedPending = false;
                userPauseGraceUntilMs = 0L;
                prepareUntil = 0;
                if (handler != null) handler.removeCallbacks(syncLoop);
                nativeMediaAction("stop", 0);
                releaseFocus();
                stopForegroundCompat();
                stopSelf();
            }

            @Override
            public void onSkipToNext() {
                nativeMediaAction("next", 0);
                scheduleSyncSoon();
            }

            @Override
            public void onSkipToPrevious() {
                nativeMediaAction("prev", 0);
                scheduleSyncSoon();
            }

            @Override
            public void onSeekTo(long pos) {
                nativeMediaAction("seek", pos);
                scheduleSyncSoon();
            }

            @Override
            public void onPlayFromMediaId(String mediaId, Bundle extras) {
                if (mediaId != null && !mediaId.isEmpty()) {
                    stopped = false;
                    userPausedPending = false;
                    userPauseGraceUntilMs = 0L;
                    prepareUntil = android.os.SystemClock.elapsedRealtime() + 5000;
                    nativePlayMediaId(mediaId);
                    scheduleSyncSoon();
                }
            }

            @Override
            public void onPlayFromSearch(String query, Bundle extras) {
                stopped = false;
                userPausedPending = false;
                userPauseGraceUntilMs = 0L;
                prepareUntil = android.os.SystemClock.elapsedRealtime() + 5000;
                nativeSearchAndPlay(query != null ? query : "");
                scheduleSyncSoon();
            }

            @Override
            public void onCustomAction(String action, Bundle extras) {
                if (ACTION_TOGGLE_LIKE.equals(action) || ACTION_TOGGLE_DISLIKE.equals(action)) {
                    nativeMediaAction(ACTION_TOGGLE_LIKE.equals(action) ? "toggle_like" : "toggle_dislike", 0);
                    scheduleSyncSoon();
                }
            }
        });
        session.setActive(true);
        setSessionToken(session.getSessionToken());

        handler.post(syncLoop);
    }

    @Override
    public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (level >= TRIM_MEMORY_MODERATE) {
            cachedArt = null;
            lastArtPath = "";
        }
        if (!appTrimRegistered) {
            try {
                nativeTrimMemory(level);
            } catch (Throwable ignored) {}
        }
    }

    @Override
    public void onLowMemory() {
        super.onLowMemory();
        cachedArt = null;
        lastArtPath = "";
        if (!appTrimRegistered) {
            try {
                nativeTrimMemory(TRIM_MEMORY_COMPLETE);
            } catch (Throwable ignored) {}
        }
    }

    @Override
    public void onDestroy() {
        if (activeInstance == this) {
            activeInstance = null;
        }
        unregisterReceiver(receiver);
        if (audio != null) {
            try {
                audio.unregisterAudioDeviceCallback(audioDeviceCallback);
            } catch (Throwable ignored) {}
        }
        releaseFocus();
        if (handler != null) {
            handler.removeCallbacks(syncLoop);
        }
        if (session != null) {
            session.setActive(false);
            session.release();
        }
        cachedArt = null;
        lastTrackId = "";
        lastArtPath = "";
        stopForegroundCompat();
        try {
            nativeServiceDestroyed();
        } catch (Throwable ignored) {}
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

    // Makepad generates the application package at build time.
    private int ratingIcon(boolean like, boolean selected) {
        String name = (like ? "noctune_heart" : "noctune_heart_off") + (selected ? "_filled" : "");
        int icon = getResources().getIdentifier(name, "drawable", getPackageName());
        return icon != 0 ? icon : (like ? android.R.drawable.ic_input_add : android.R.drawable.ic_delete);
    }

    private void syncPlaybackState() {
        if (session == null) return;
        if (handler != null) {
            handler.removeCallbacks(syncLoop);
        }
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
                        ACTION_TOGGLE_DISLIKE,
                        isDisliked ? "Убрать дизлайк" : "Не нравится",
                        ratingIcon(false, isDisliked)
                ).build());

                pb.addCustomAction(new PlaybackState.CustomAction.Builder(
                        ACTION_TOGGLE_LIKE,
                        isLiked ? "Убрать лайк" : "Нравится",
                        ratingIcon(true, isLiked)
                ).build());
                session.setPlaybackState(pb.build());
            }

            if (pbState == PlaybackState.STATE_STOPPED) {
                cachedArt = null;
                lastTrackId = "";
                lastArtPath = "";
                lastDuration = -1;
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

            boolean active = pbState == PlaybackState.STATE_PLAYING || pbState == PlaybackState.STATE_BUFFERING;
            if (active) {
                stopped = false;
            } else {
                userPausedPending = false;
                userPauseGraceUntilMs = 0L;
            }
            if (stopped) return;
            if (active || (foregroundStarted && pbState == PlaybackState.STATE_PAUSED)) {
                if (active) prepareUntil = 0;
                if (!foregroundStarted || changed || ratingChanged || shownState != pbState) {
                    shownState = pbState;
                    updateForegroundNotification(title, artist);
                }
                boolean pauseGraceActive = userPausedPending
                        && android.os.SystemClock.elapsedRealtime() < userPauseGraceUntilMs;
                if (!pauseGraceActive) {
                    userPausedPending = false;
                }
                if (active && !focused && !resumeOnGain && !pauseGraceActive) {
                    focused = audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED;
                    if (!focused) nativeMediaAction("pause", 0);
                } else if (!active && focused) {
                    releaseFocus();
                }
                if (handler != null) {
                    if (pauseGraceActive && active) {
                        handler.postDelayed(syncLoop, 200);
                    } else if (active) {
                        handler.postDelayed(syncLoop, 1000);
                    } else if (prepareUntil != 0 && android.os.SystemClock.elapsedRealtime() < prepareUntil) {
                        handler.postDelayed(syncLoop, 500);
                    } else {
                        prepareUntil = 0;
                    }
                }
            } else if (android.os.SystemClock.elapsedRealtime() >= prepareUntil &&
                    (foregroundStarted || prepareUntil != 0)) {
                prepareUntil = 0;
                cachedArt = null;
                releaseFocus();
                stopForegroundCompat();
                stopSelf();
            } else if (prepareUntil != 0 && android.os.SystemClock.elapsedRealtime() < prepareUntil && handler != null) {
                handler.postDelayed(syncLoop, 500);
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
                String path = f.getAbsolutePath();
                BitmapFactory.Options bounds = new BitmapFactory.Options();
                bounds.inJustDecodeBounds = true;
                BitmapFactory.decodeFile(path, bounds);
                int maxDim = Math.max(bounds.outWidth, bounds.outHeight);
                int sample = 1;
                while (maxDim / sample > 320 && sample < 32) {
                    sample *= 2;
                }
                BitmapFactory.Options opts = new BitmapFactory.Options();
                opts.inSampleSize = sample;
                return BitmapFactory.decodeFile(path, opts);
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
                .addAction(ratingIcon(false, lastIsDisliked),
                        lastIsDisliked ? "Убрать дизлайк" : "Не нравится", command("toggle_dislike", 6))
                .addAction(android.R.drawable.ic_media_previous, "Назад", command("prev", 1));
        if (shownState == PlaybackState.STATE_PAUSED)
            b.addAction(android.R.drawable.ic_media_play, "Играть", command("play", 2));
        else b.addAction(android.R.drawable.ic_media_pause, "Пауза", command("pause", 3));
        b.addAction(android.R.drawable.ic_media_next, "Далее", command("next", 4))
                .addAction(ratingIcon(true, lastIsLiked),
                        lastIsLiked ? "Убрать лайк" : "Нравится", command("toggle_like", 5))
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
