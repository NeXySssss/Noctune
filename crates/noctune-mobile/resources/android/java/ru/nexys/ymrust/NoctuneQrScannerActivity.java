package ru.nexys.ymrust;

import android.Manifest;
import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.ImageFormat;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.graphics.PorterDuff;
import android.graphics.PorterDuffXfermode;
import android.graphics.RectF;
import android.graphics.SurfaceTexture;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.provider.Settings;
import android.util.Log;
import android.util.Size;
import android.util.TypedValue;
import android.view.Display;
import android.view.Gravity;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Pure-SDK Camera2 QR scanner Activity backed by Rust `rqrr` via JNI (zero Gradle / Play Services).
 * Handles runtime CAMERA permission requests directly and closes automatically once a Noctune
 * Sync or Jam QR code is decoded.
 */
public class NoctuneQrScannerActivity extends Activity {
    private static final String TAG = "NoctuneQrScanner";
    private static final int REQ_CAMERA = 4201;

    private TextureView previewView;
    private View permissionGate;
    private TextView statusHint;
    private TextView torchButton;
    private TextView permActionButton;

    private final Object cameraLock = new Object();
    private final Object readerLock = new Object();
    private boolean isResumed = false;
    private int cameraGeneration = 0;
    private HandlerThread bgThread;
    private Handler bgHandler;
    private AtomicBoolean openQuitFlag;
    private CameraDevice cameraDevice;
    private CameraCaptureSession captureSession;
    private CaptureRequest.Builder previewBuilder;
    private ImageReader imageReader;
    private Surface previewSurface;
    private String cameraId;
    private Size previewSize = new Size(1280, 720);
    private int sensorOrientation = 90;
    private boolean hasFlash = false;
    private boolean torchOn = false;
    private boolean permPermanentlyDenied = false;
    private boolean cameraOpening = false;
    private long lastDecodeMs = 0;
    private final ThreadLocal<byte[]> yScratchLocal = new ThreadLocal<>();
    private final AtomicBoolean decoded = new AtomicBoolean(false);

    private static native String nativeDecodeQrGrayscale(byte[] yPlane, int width, int height, int rowStride);
    private static native void nativeOnQrScanned(String payload);
    private static native void nativeOnPermissionResult(String permission, int granted);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        buildUi();
        if (hasCameraPermission()) {
            showPermissionGate(false);
        } else {
            showPermissionGate(true);
            requestCameraPermission();
        }
    }

    private int dp(int v) {
        return Math.round(TypedValue.applyDimension(
                TypedValue.COMPLEX_UNIT_DIP, v, getResources().getDisplayMetrics()));
    }

    private void buildUi() {
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(Color.parseColor("#08080A"));

        previewView = new TextureView(this);
        root.addView(previewView, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        ViewfinderOverlay overlay = new ViewfinderOverlay(this);
        root.addView(overlay, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        // Top bar
        LinearLayout topBar = new LinearLayout(this);
        topBar.setOrientation(LinearLayout.HORIZONTAL);
        topBar.setGravity(Gravity.CENTER_VERTICAL);
        topBar.setPadding(dp(16), dp(42), dp(16), dp(12));

        TextView closeBtn = makePillButton("Закрыть", Color.parseColor("#26FFFFFF"), Color.parseColor("#F3EFE8"));
        closeBtn.setOnClickListener(v -> finish());
        topBar.addView(closeBtn);

        TextView title = new TextView(this);
        title.setText("Сканер QR");
        title.setTextColor(Color.parseColor("#F3EFE8"));
        title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        title.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams titleLp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f);
        topBar.addView(title, titleLp);

        torchButton = makePillButton("Фонарик", Color.parseColor("#26FFFFFF"), Color.parseColor("#F3EFE8"));
        torchButton.setVisibility(View.INVISIBLE);
        torchButton.setOnClickListener(v -> toggleTorch());
        topBar.addView(torchButton);

        root.addView(topBar, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.TOP));

        // Bottom hint
        statusHint = new TextView(this);
        statusHint.setText("Наведите камеру на QR-код синхронизации\nили комнаты Jam на компьютере");
        statusHint.setTextColor(Color.parseColor("#F3EFE8"));
        statusHint.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        statusHint.setGravity(Gravity.CENTER);
        statusHint.setPadding(dp(24), dp(14), dp(24), dp(44));
        root.addView(statusHint, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM));

        // Permission gate overlay
        LinearLayout gate = new LinearLayout(this);
        gate.setOrientation(LinearLayout.VERTICAL);
        gate.setGravity(Gravity.CENTER);
        gate.setBackgroundColor(Color.parseColor("#F008080A"));
        gate.setPadding(dp(28), dp(28), dp(28), dp(28));

        TextView permTitle = new TextView(this);
        permTitle.setText("Нужен доступ к камере");
        permTitle.setTextColor(Color.parseColor("#F3EFE8"));
        permTitle.setTextSize(TypedValue.COMPLEX_UNIT_SP, 20);
        permTitle.setGravity(Gravity.CENTER);
        gate.addView(permTitle);

        TextView permDesc = new TextView(this);
        permDesc.setText("Разрешите доступ к камере, чтобы сканировать QR-коды синхронизации и Noctune Jam.");
        permDesc.setTextColor(Color.parseColor("#9C9891"));
        permDesc.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        permDesc.setGravity(Gravity.CENTER);
        LinearLayout.LayoutParams descLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        descLp.topMargin = dp(10);
        descLp.bottomMargin = dp(22);
        gate.addView(permDesc, descLp);

        permActionButton = makePillButton("Разрешить камеру", Color.parseColor("#F3EFE8"), Color.parseColor("#08080A"));
        permActionButton.setPadding(dp(24), dp(14), dp(24), dp(14));
        permActionButton.setOnClickListener(v -> {
            if (permPermanentlyDenied) {
                openAppSettings();
            } else {
                requestCameraPermission();
            }
        });
        gate.addView(permActionButton);

        TextView gateClose = makePillButton("Назад", Color.parseColor("#18181C"), Color.parseColor("#F3EFE8"));
        gateClose.setPadding(dp(24), dp(12), dp(24), dp(12));
        LinearLayout.LayoutParams closeLp = new LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        closeLp.topMargin = dp(12);
        gateClose.setOnClickListener(v -> finish());
        gate.addView(gateClose, closeLp);

        permissionGate = gate;
        root.addView(permissionGate, new FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

        setContentView(root);
    }

    private TextView makePillButton(String text, int bg, int fg) {
        TextView tv = new TextView(this);
        tv.setText(text);
        tv.setTextColor(fg);
        tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
        tv.setPadding(dp(14), dp(10), dp(14), dp(10));
        android.graphics.drawable.GradientDrawable gd = new android.graphics.drawable.GradientDrawable();
        gd.setColor(bg);
        gd.setCornerRadius(dp(20));
        tv.setBackground(gd);
        return tv;
    }

    private boolean hasCameraPermission() {
        return Build.VERSION.SDK_INT < Build.VERSION_CODES.M
                || checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED;
    }

    private void requestCameraPermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            requestPermissions(new String[]{Manifest.permission.CAMERA}, REQ_CAMERA);
        }
    }

    private void openAppSettings() {
        try {
            Intent intent = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS);
            intent.setData(Uri.fromParts("package", getPackageName(), null));
            startActivity(intent);
        } catch (Throwable ignored) {
        }
    }

    private void showPermissionGate(boolean show) {
        if (permissionGate != null) {
            permissionGate.setVisibility(show ? View.VISIBLE : View.GONE);
        }
        if (show && permActionButton != null) {
            permActionButton.setText(permPermanentlyDenied ? "Открыть настройки" : "Разрешить камеру");
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode != REQ_CAMERA) {
            return;
        }
        boolean granted = grantResults != null
                && grantResults.length > 0
                && grantResults[0] == PackageManager.PERMISSION_GRANTED;
        if (granted) {
            permPermanentlyDenied = false;
        } else if (grantResults != null && grantResults.length > 0
                && Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            permPermanentlyDenied = !shouldShowRequestPermissionRationale(Manifest.permission.CAMERA);
        }
        try {
            nativeOnPermissionResult(Manifest.permission.CAMERA, granted ? 1 : 0);
        } catch (UnsatisfiedLinkError ignored) {
        }
        showPermissionGate(!granted);
        if (granted) {
            boolean active;
            synchronized (cameraLock) {
                active = isResumed;
            }
            if (active) {
                startBgThread();
                startCameraIfReady();
            }
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        synchronized (cameraLock) {
            isResumed = true;
        }
        startBgThread();
        if (hasCameraPermission()) {
            permPermanentlyDenied = false;
            showPermissionGate(false);
            startCameraIfReady();
        } else {
            showPermissionGate(true);
        }
    }

    @Override
    protected void onPause() {
        synchronized (cameraLock) {
            isResumed = false;
        }
        closeCamera();
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        closeCamera();
        super.onDestroy();
    }

    private void startBgThread() {
        synchronized (cameraLock) {
            startBgThreadLocked();
        }
    }

    private void startBgThreadLocked() {
        if (bgThread == null) {
            bgThread = new HandlerThread("NoctuneQrCam");
            bgThread.start();
            bgHandler = new Handler(bgThread.getLooper());
        }
    }

    private void stopBgThread(HandlerThread thread) {
        if (thread != null) {
            thread.quitSafely();
            if (Thread.currentThread() != thread) {
                try {
                    thread.join(500);
                } catch (InterruptedException ignored) {
                    Thread.currentThread().interrupt();
                }
            }
        }
    }

    private void quitIfDetached(AtomicBoolean flag, HandlerThread thread) {
        if (flag != null && thread != null && flag.getAndSet(false)) {
            thread.quitSafely();
        }
    }

    private void startCameraIfReady() {
        previewView.setSurfaceTextureListener(new TextureView.SurfaceTextureListener() {
            @Override
            public void onSurfaceTextureAvailable(SurfaceTexture surface, int width, int height) {
                if (hasCameraPermission()) {
                    openCamera(width, height);
                }
            }

            @Override
            public void onSurfaceTextureSizeChanged(SurfaceTexture surface, int width, int height) {
                configureTransform(width, height);
            }

            @Override
            public boolean onSurfaceTextureDestroyed(SurfaceTexture surface) {
                closeCamera();
                return true;
            }

            @Override
            public void onSurfaceTextureUpdated(SurfaceTexture surface) {
            }
        });
        if (previewView.isAvailable()) {
            openCamera(previewView.getWidth(), previewView.getHeight());
        }
    }

    private void openCamera(int viewWidth, int viewHeight) {
        if (!hasCameraPermission() || previewView == null) {
            return;
        }
        SurfaceTexture texture = previewView.getSurfaceTexture();
        if (texture == null) {
            return;
        }
        final int generation;
        final HandlerThread openThread;
        final Handler handler;
        final AtomicBoolean quitAfterOpenCallback = new AtomicBoolean(false);
        synchronized (cameraLock) {
            if (!isResumed || cameraDevice != null || cameraOpening) {
                return;
            }
            startBgThreadLocked();
            openThread = bgThread;
            handler = bgHandler;
            if (openThread == null || handler == null) {
                return;
            }
            cameraOpening = true;
            generation = ++cameraGeneration;
            openQuitFlag = quitAfterOpenCallback;
        }
        CameraManager mgr = (CameraManager) getSystemService(Context.CAMERA_SERVICE);
        if (mgr == null) {
            synchronized (cameraLock) {
                if (generation == cameraGeneration) {
                    cameraOpening = false;
                    openQuitFlag = null;
                }
            }
            quitIfDetached(quitAfterOpenCallback, openThread);
            return;
        }
        ImageReader localReader = null;
        Surface localSurface = null;
        boolean stored = false;
        try {
            String chosenId = chooseBackCamera(mgr);
            if (chosenId == null) {
                synchronized (cameraLock) {
                    if (generation == cameraGeneration) {
                        cameraOpening = false;
                        openQuitFlag = null;
                    }
                }
                quitIfDetached(quitAfterOpenCallback, openThread);
                runOnUiThread(() -> statusHint.setText("Камера не найдена на этом устройстве"));
                return;
            }
            CameraCharacteristics chars = mgr.getCameraCharacteristics(chosenId);
            Boolean flashAvail = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE);
            boolean flash = flashAvail != null && flashAvail;
            Integer sensorOrient = chars.get(CameraCharacteristics.SENSOR_ORIENTATION);
            int orientation = sensorOrient != null ? sensorOrient : 90;

            Size chosenPreviewSize = new Size(1280, 720);
            Size analysisSize = new Size(960, 720);
            StreamConfigurationMap map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
            if (map != null) {
                Size[] texSizes = map.getOutputSizes(SurfaceTexture.class);
                if (texSizes != null && texSizes.length > 0) {
                    chosenPreviewSize = pickBestSize(texSizes, 1280, 720);
                }
                Size[] yuvSizes = map.getOutputSizes(ImageFormat.YUV_420_888);
                if (yuvSizes != null && yuvSizes.length > 0) {
                    analysisSize = pickBestSize(yuvSizes, 960, 720);
                }
            }

            texture.setDefaultBufferSize(chosenPreviewSize.getWidth(), chosenPreviewSize.getHeight());
            localSurface = new Surface(texture);
            localReader = ImageReader.newInstance(
                    analysisSize.getWidth(), analysisSize.getHeight(), ImageFormat.YUV_420_888, 2);
            localReader.setOnImageAvailableListener(this::onFrameAvailable, handler);

            synchronized (cameraLock) {
                if (!isResumed || generation != cameraGeneration) {
                    return;
                }
                cameraId = chosenId;
                hasFlash = flash;
                sensorOrientation = orientation;
                previewSize = chosenPreviewSize;
                imageReader = localReader;
                previewSurface = localSurface;
                stored = true;
            }

            runOnUiThread(() -> {
                torchButton.setVisibility(flash ? View.VISIBLE : View.INVISIBLE);
                configureTransform(viewWidth, viewHeight);
            });

            mgr.openCamera(chosenId, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice camera) {
                    ImageReader r = null;
                    Surface s = null;
                    Handler h = null;
                    boolean closeImmediately = false;
                    synchronized (cameraLock) {
                        if (!isResumed || generation != cameraGeneration) {
                            if (generation == cameraGeneration) {
                                cameraOpening = false;
                                openQuitFlag = null;
                            }
                            closeImmediately = true;
                        } else {
                            cameraOpening = false;
                            openQuitFlag = null;
                            cameraDevice = camera;
                            r = imageReader;
                            s = previewSurface;
                            h = bgHandler;
                        }
                    }
                    if (closeImmediately) {
                        safeClose(camera);
                        quitIfDetached(quitAfterOpenCallback, openThread);
                        return;
                    }
                    createPreviewSession(camera, r, s, h, generation);
                }

                @Override
                public void onDisconnected(CameraDevice camera) {
                    synchronized (cameraLock) {
                        if (generation == cameraGeneration) {
                            cameraOpening = false;
                            openQuitFlag = null;
                            if (cameraDevice == camera) {
                                cameraDevice = null;
                            }
                        }
                    }
                    safeClose(camera);
                    quitIfDetached(quitAfterOpenCallback, openThread);
                }

                @Override
                public void onError(CameraDevice camera, int error) {
                    boolean current;
                    synchronized (cameraLock) {
                        current = (generation == cameraGeneration);
                        if (current) {
                            cameraOpening = false;
                            openQuitFlag = null;
                            if (cameraDevice == camera) {
                                cameraDevice = null;
                            }
                        }
                    }
                    safeClose(camera);
                    quitIfDetached(quitAfterOpenCallback, openThread);
                    if (current) {
                        runOnUiThread(() -> statusHint.setText("Не удалось запустить камеру (код " + error + ")"));
                    }
                }
            }, handler);
        } catch (CameraAccessException | SecurityException | IllegalArgumentException | IllegalStateException e) {
            ImageReader rToClose = null;
            Surface sToRelease = null;
            synchronized (cameraLock) {
                if (generation == cameraGeneration) {
                    cameraOpening = false;
                    openQuitFlag = null;
                    if (stored) {
                        rToClose = imageReader;
                        imageReader = null;
                        sToRelease = previewSurface;
                        previewSurface = null;
                    }
                }
            }
            if (rToClose != null) {
                synchronized (readerLock) {
                    safeClose(rToClose);
                }
            }
            safeRelease(sToRelease);
            quitIfDetached(quitAfterOpenCallback, openThread);
            Log.e(TAG, "openCamera failed", e);
            runOnUiThread(() -> statusHint.setText("Не удалось открыть камеру"));
        } finally {
            if (!stored) {
                safeClose(localReader);
                safeRelease(localSurface);
                quitIfDetached(quitAfterOpenCallback, openThread);
            }
        }
    }

    private String chooseBackCamera(CameraManager mgr) throws CameraAccessException {
        String fallback = null;
        for (String id : mgr.getCameraIdList()) {
            CameraCharacteristics c = mgr.getCameraCharacteristics(id);
            Integer facing = c.get(CameraCharacteristics.LENS_FACING);
            if (fallback == null) {
                fallback = id;
            }
            if (facing != null && facing == CameraCharacteristics.LENS_FACING_BACK) {
                return id;
            }
        }
        return fallback;
    }

    private Size pickBestSize(Size[] sizes, int targetW, int targetH) {
        Size best = sizes[0];
        int bestScore = Integer.MAX_VALUE;
        for (Size s : sizes) {
            if (s.getWidth() < 480 || s.getHeight() < 360) {
                continue;
            }
            if (s.getWidth() > 1920 || s.getHeight() > 1440) {
                continue;
            }
            int score = Math.abs(s.getWidth() - targetW) + Math.abs(s.getHeight() - targetH);
            if (score < bestScore) {
                bestScore = score;
                best = s;
            }
        }
        return best;
    }

    private void configureTransform(int viewWidth, int viewHeight) {
        if (previewView == null || viewWidth <= 0 || viewHeight <= 0) {
            return;
        }
        final Size size;
        final int orient;
        synchronized (cameraLock) {
            size = previewSize;
            orient = sensorOrientation;
        }
        if (size == null || size.getWidth() <= 0 || size.getHeight() <= 0) {
            return;
        }
        int rotation = Surface.ROTATION_0;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Display display = getDisplay();
            if (display != null) {
                rotation = display.getRotation();
            }
        } else {
            WindowManager wm = getWindowManager();
            if (wm != null && wm.getDefaultDisplay() != null) {
                rotation = wm.getDefaultDisplay().getRotation();
            }
        }
        int displayDegrees;
        switch (rotation) {
            case Surface.ROTATION_90:
                displayDegrees = 90;
                break;
            case Surface.ROTATION_180:
                displayDegrees = 180;
                break;
            case Surface.ROTATION_270:
                displayDegrees = 270;
                break;
            case Surface.ROTATION_0:
            default:
                displayDegrees = 0;
                break;
        }
        boolean naturalSwapped = (orient == 90 || orient == 270);
        float natW = naturalSwapped ? size.getHeight() : size.getWidth();
        float natH = naturalSwapped ? size.getWidth() : size.getHeight();
        RectF viewRect = new RectF(0, 0, viewWidth, viewHeight);
        RectF natRect = new RectF(0, 0, natW, natH);
        float centerX = viewRect.centerX();
        float centerY = viewRect.centerY();
        Matrix matrix = new Matrix();
        natRect.offset(centerX - natRect.centerX(), centerY - natRect.centerY());
        matrix.setRectToRect(viewRect, natRect, Matrix.ScaleToFit.FILL);
        float scale;
        if (displayDegrees == 90 || displayDegrees == 270) {
            scale = Math.max(viewWidth / natH, viewHeight / natW);
        } else {
            scale = Math.max(viewWidth / natW, viewHeight / natH);
        }
        matrix.postScale(scale, scale, centerX, centerY);
        if (displayDegrees != 0) {
            matrix.postRotate(displayDegrees == 180 ? 180f : -displayDegrees, centerX, centerY);
        }
        previewView.setTransform(matrix);
    }

    private void createPreviewSession(
            CameraDevice camera,
            ImageReader reader,
            Surface previewSurf,
            Handler handler,
            int generation) {
        if (camera == null || reader == null || previewSurf == null || handler == null) {
            return;
        }
        try {
            Surface readerSurface = reader.getSurface();
            if (!previewSurf.isValid() || !readerSurface.isValid()) {
                return;
            }
            CaptureRequest.Builder builder = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            builder.addTarget(previewSurf);
            builder.addTarget(readerSurface);
            builder.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            builder.set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON);
            synchronized (cameraLock) {
                if (!isResumed || generation != cameraGeneration || cameraDevice != camera) {
                    return;
                }
                previewBuilder = builder;
            }
            camera.createCaptureSession(
                    Arrays.asList(previewSurf, readerSurface),
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession session) {
                            CaptureRequest.Builder b;
                            Handler h;
                            boolean closeSession = false;
                            synchronized (cameraLock) {
                                if (!isResumed
                                        || generation != cameraGeneration
                                        || cameraDevice != camera
                                        || previewBuilder == null) {
                                    closeSession = true;
                                    b = null;
                                    h = null;
                                } else {
                                    captureSession = session;
                                    b = previewBuilder;
                                    h = bgHandler;
                                }
                            }
                            if (closeSession) {
                                safeClose(session);
                                return;
                            }
                            try {
                                session.setRepeatingRequest(b.build(), null, h);
                            } catch (CameraAccessException | IllegalStateException e) {
                                Log.e(TAG, "setRepeatingRequest failed", e);
                            }
                        }

                        @Override
                        public void onConfigureFailed(CameraCaptureSession session) {
                            boolean current;
                            synchronized (cameraLock) {
                                current = (generation == cameraGeneration);
                            }
                            safeClose(session);
                            if (current) {
                                runOnUiThread(() -> statusHint.setText("Не удалось настроить поток камеры"));
                            }
                        }
                    },
                    handler);
        } catch (CameraAccessException | IllegalStateException | IllegalArgumentException e) {
            Log.e(TAG, "createPreviewSession failed", e);
        }
    }

    private void toggleTorch() {
        final CameraCaptureSession session;
        final CaptureRequest.Builder builder;
        final Handler handler;
        final boolean prevTorch;
        final boolean nextTorch;
        synchronized (cameraLock) {
            if (!hasFlash || captureSession == null || previewBuilder == null) {
                return;
            }
            session = captureSession;
            builder = previewBuilder;
            handler = bgHandler;
            prevTorch = torchOn;
            nextTorch = !prevTorch;
        }
        boolean updated = false;
        try {
            builder.set(
                    CaptureRequest.FLASH_MODE,
                    nextTorch ? CaptureRequest.FLASH_MODE_TORCH : CaptureRequest.FLASH_MODE_OFF);
            session.setRepeatingRequest(builder.build(), null, handler);
            synchronized (cameraLock) {
                if (captureSession == session) {
                    torchOn = nextTorch;
                    updated = true;
                }
            }
            if (updated && torchButton != null) {
                torchButton.setText(nextTorch ? "Фонарик вкл" : "Фонарик");
            }
        } catch (CameraAccessException | IllegalStateException e) {
            builder.set(
                    CaptureRequest.FLASH_MODE,
                    prevTorch ? CaptureRequest.FLASH_MODE_TORCH : CaptureRequest.FLASH_MODE_OFF);
            synchronized (cameraLock) {
                if (captureSession == session) {
                    torchOn = prevTorch;
                    updated = true;
                }
            }
            if (updated && torchButton != null) {
                torchButton.setText(prevTorch ? "Фонарик вкл" : "Фонарик");
            }
            Log.w(TAG, "toggleTorch failed", e);
        }
    }

    private void onFrameAvailable(ImageReader reader) {
        byte[] localBuf;
        int width;
        int height;
        int rowStride;
        synchronized (readerLock) {
            synchronized (cameraLock) {
                if (reader != imageReader || !isResumed || decoded.get()) {
                    return;
                }
            }
            Image image = null;
            try {
                image = reader.acquireLatestImage();
                if (image == null) {
                    return;
                }
                if (decoded.get()) {
                    return;
                }
                long now = System.currentTimeMillis();
                if (now - lastDecodeMs < 160) {
                    return;
                }
                lastDecodeMs = now;

                Image.Plane yPlane = image.getPlanes()[0];
                ByteBuffer buf = yPlane.getBuffer();
                int len = buf.remaining();
                if (len <= 0) {
                    return;
                }
                byte[] scratch = yScratchLocal.get();
                if (scratch == null || scratch.length < len) {
                    scratch = new byte[len];
                    yScratchLocal.set(scratch);
                }
                buf.get(scratch, 0, len);
                localBuf = scratch;
                width = image.getWidth();
                height = image.getHeight();
                rowStride = yPlane.getRowStride();
            } catch (IllegalStateException ignored) {
                return;
            } catch (Throwable t) {
                Log.w(TAG, "QR frame read error", t);
                return;
            } finally {
                if (image != null) {
                    try {
                        image.close();
                    } catch (Throwable ignored) {
                    }
                }
            }
        }
        try {
            String result = nativeDecodeQrGrayscale(localBuf, width, height, rowStride);
            boolean active;
            synchronized (cameraLock) {
                active = isResumed;
            }
            if (!active) {
                return;
            }
            if (result != null && !result.isEmpty()) {
                if (result.startsWith("__INVALID__")) {
                    runOnUiThread(() -> statusHint.setText("Это не QR-код Noctune — наведите на QR в приложении"));
                    return;
                }
                if (decoded.compareAndSet(false, true)) {
                    nativeOnQrScanned(result);
                    runOnUiThread(this::finish);
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "QR decode error", t);
        }
    }

    private void closeCamera() {
        CameraCaptureSession sessionToClose;
        CameraDevice deviceToClose;
        ImageReader readerToClose;
        Surface surfaceToRelease;
        HandlerThread threadToStop = null;
        synchronized (cameraLock) {
            cameraGeneration++;
            if (cameraOpening && cameraDevice == null && openQuitFlag != null) {
                openQuitFlag.set(true);
                bgThread = null;
                bgHandler = null;
                openQuitFlag = null;
            } else {
                threadToStop = bgThread;
                bgThread = null;
                bgHandler = null;
                openQuitFlag = null;
            }
            cameraOpening = false;
            sessionToClose = captureSession;
            captureSession = null;
            deviceToClose = cameraDevice;
            cameraDevice = null;
            previewBuilder = null;
            readerToClose = imageReader;
            imageReader = null;
            surfaceToRelease = previewSurface;
            previewSurface = null;
            torchOn = false;
        }
        safeClose(sessionToClose);
        safeClose(deviceToClose);
        if (readerToClose != null) {
            synchronized (readerLock) {
                safeClose(readerToClose);
            }
        }
        safeRelease(surfaceToRelease);
        stopBgThread(threadToStop);
        if (torchButton != null) {
            runOnUiThread(() -> {
                if (torchButton != null) {
                    torchButton.setText("Фонарик");
                }
            });
        }
    }

    private static void safeClose(AutoCloseable closeable) {
        if (closeable != null) {
            try {
                closeable.close();
            } catch (Throwable ignored) {
            }
        }
    }

    private static void safeRelease(Surface surface) {
        if (surface != null) {
            try {
                surface.release();
            } catch (Throwable ignored) {
            }
        }
    }

    /** Dark scrim with transparent centered square cutout and Noctune amber corner brackets. */
    private static class ViewfinderOverlay extends View {
        private final Paint scrimPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint clearPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final Paint cornerPaint = new Paint(Paint.ANTI_ALIAS_FLAG);
        private final RectF frame = new RectF();

        ViewfinderOverlay(Context context) {
            super(context);
            setLayerType(LAYER_TYPE_HARDWARE, null);
            scrimPaint.setColor(Color.parseColor("#9A08080A"));
            clearPaint.setXfermode(new PorterDuffXfermode(PorterDuff.Mode.CLEAR));
            cornerPaint.setColor(Color.parseColor("#FF6B2C"));
            cornerPaint.setStyle(Paint.Style.STROKE);
            cornerPaint.setStrokeCap(Paint.Cap.ROUND);
            cornerPaint.setStrokeWidth(context.getResources().getDisplayMetrics().density * 3.5f);
        }

        @Override
        protected void onDraw(Canvas canvas) {
            int w = getWidth();
            int h = getHeight();
            float side = Math.min(w, h) * 0.68f;
            float left = (w - side) * 0.5f;
            float top = (h - side) * 0.45f;
            float r = getResources().getDisplayMetrics().density * 18f;
            frame.set(left, top, left + side, top + side);

            canvas.drawRect(0, 0, w, h, scrimPaint);
            canvas.drawRoundRect(frame, r, r, clearPaint);

            float len = side * 0.14f;
            // Top-left
            canvas.drawLine(left, top + len, left, top + r * 0.4f, cornerPaint);
            canvas.drawLine(left + r * 0.4f, top, left + len, top, cornerPaint);
            // Top-right
            canvas.drawLine(left + side - len, top, left + side - r * 0.4f, top, cornerPaint);
            canvas.drawLine(left + side, top + r * 0.4f, left + side, top + len, cornerPaint);
            // Bottom-left
            canvas.drawLine(left, top + side - len, left, top + side - r * 0.4f, cornerPaint);
            canvas.drawLine(left + r * 0.4f, top + side, left + len, top + side, cornerPaint);
            // Bottom-right
            canvas.drawLine(left + side - len, top + side, left + side - r * 0.4f, top + side, cornerPaint);
            canvas.drawLine(left + side, top + side - len, left + side, top + side - r * 0.4f, cornerPaint);
        }
    }
}
