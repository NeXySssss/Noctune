package ru.nexys.ymrust;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Intent;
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

        session = new MediaSession(this, "YM-Rust");
        session.setFlags(
                MediaSession.FLAG_HANDLES_MEDIA_BUTTONS
                        | MediaSession.FLAG_HANDLES_TRANSPORT_CONTROLS
        );
        session.setCallback(new MediaSession.Callback() {
            @Override
            public void onPlay() {
                nativeMediaAction("play", 0);
                syncPlaybackState();
            }

            @Override
            public void onPause() {
                nativeMediaAction("pause", 0);
                syncPlaybackState();
            }

            @Override
            public void onStop() {
                nativeMediaAction("stop", 0);
                stopForegroundCompat();
                syncPlaybackState();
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
                    nativePlayMediaId(mediaId);
                    syncPlaybackState();
                }
            }

            @Override
            public void onPlayFromSearch(String query, Bundle extras) {
                nativeSearchAndPlay(query != null ? query : "");
                syncPlaybackState();
            }

            @Override
            public void onCustomAction(String action, Bundle extras) {
                if (ACTION_TOGGLE_LIKE.equals(action)) {
                    nativeMediaAction("toggle_like", 0);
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

            int pbState;
            float speed = 0.0f;
            if ("playing".equals(stateStr)) {
                pbState = PlaybackState.STATE_PLAYING;
                speed = 1.0f;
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
                    | PlaybackState.ACTION_SKIP_TO_NEXT
                    | PlaybackState.ACTION_SKIP_TO_PREVIOUS
                    | PlaybackState.ACTION_SEEK_TO
                    | PlaybackState.ACTION_PLAY_FROM_MEDIA_ID
                    | PlaybackState.ACTION_PLAY_FROM_SEARCH;

            PlaybackState.Builder pb = new PlaybackState.Builder()
                    .setActions(actions)
                    .setState(pbState, posMs, speed);

            pb.addCustomAction(new PlaybackState.CustomAction.Builder(
                    ACTION_TOGGLE_LIKE,
                    isLiked ? "Убрать лайк" : "Нравится",
                    isLiked ? android.R.drawable.btn_star_big_on : android.R.drawable.btn_star_big_off
            ).build());

            session.setPlaybackState(pb.build());

            if (!trackId.isEmpty() && (!trackId.equals(lastTrackId) || !artUrl.equals(lastArtPath))) {
                lastTrackId = trackId;
                lastArtPath = artUrl;
                cachedArt = loadLocalArt(artUrl);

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

            if (pbState == PlaybackState.STATE_PLAYING || pbState == PlaybackState.STATE_BUFFERING) {
                updateForegroundNotification(title, artist);
            } else if (pbState == PlaybackState.STATE_STOPPED && foregroundStarted) {
                stopForegroundCompat();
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
                .setOngoing(true)
                .setStyle(new Notification.MediaStyle().setMediaSession(session.getSessionToken()));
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
