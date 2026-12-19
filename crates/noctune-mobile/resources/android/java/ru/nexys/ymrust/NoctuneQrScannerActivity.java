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
import android.view.Gravity;
import android.view.Surface;
import android.view.TextureView;
import android.view.View;
import android.view.ViewGroup;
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

    private HandlerThread bgThread;
    private Handler bgHandler;
    private CameraDevice cameraDevice;
    private CameraCaptureSession captureSession;
    private CaptureRequest.Builder previewBuilder;
    private ImageReader imageReader;
    private String cameraId;
    private Size previewSize = new Size(1280, 720);
    private boolean hasFlash = false;
    private boolean torchOn = false;
    private boolean permRequestedOnce = false;
    private boolean cameraOpening = false;
    private long lastDecodeMs = 0;
    private byte[] yScratch;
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
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M
                    && permRequestedOnce
                    && !shouldShowRequestPermissionRationale(Manifest.permission.CAMERA)) {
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
            permRequestedOnce = true;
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
        if (show && permActionButton != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            boolean permanent = permRequestedOnce
                    && !shouldShowRequestPermissionRationale(Manifest.permission.CAMERA);
            permActionButton.setText(permanent ? "Открыть настройки" : "Разрешить камеру");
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
        try {
            nativeOnPermissionResult(Manifest.permission.CAMERA, granted ? 1 : 0);
        } catch (UnsatisfiedLinkError ignored) {
        }
        showPermissionGate(!granted);
        if (granted) {
            startBgThread();
            startCameraIfReady();
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        startBgThread();
        if (hasCameraPermission()) {
            showPermissionGate(false);
            startCameraIfReady();
        } else {
            showPermissionGate(true);
        }
    }

    @Override
    protected void onPause() {
        closeCamera();
        stopBgThread();
        super.onPause();
    }

    private void startBgThread() {
        if (bgThread == null) {
            bgThread = new HandlerThread("NoctuneQrCam");
            bgThread.start();
            bgHandler = new Handler(bgThread.getLooper());
        }
    }

    private void stopBgThread() {
        if (bgThread != null) {
            bgThread.quitSafely();
            try {
                bgThread.join(500);
            } catch (InterruptedException ignored) {
            }
            bgThread = null;
            bgHandler = null;
        }
    }

    private void startCameraIfReady() {
        if (previewView.isAvailable()) {
            openCamera(previewView.getWidth(), previewView.getHeight());
        } else {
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
                    return true;
                }

                @Override
                public void onSurfaceTextureUpdated(SurfaceTexture surface) {
                }
            });
        }
    }

    private void openCamera(int viewWidth, int viewHeight) {
        if (cameraDevice != null || cameraOpening || !hasCameraPermission()) {
            return;
        }
        startBgThread();
        cameraOpening = true;
        CameraManager mgr = (CameraManager) getSystemService(Context.CAMERA_SERVICE);
        if (mgr == null) {
            cameraOpening = false;
            return;
        }
        try {
            cameraId = chooseBackCamera(mgr);
            if (cameraId == null) {
                cameraOpening = false;
                runOnUiThread(() -> statusHint.setText("Камера не найдена на этом устройстве"));
                return;
            }
            CameraCharacteristics chars = mgr.getCameraCharacteristics(cameraId);
            Boolean flashAvail = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE);
            hasFlash = flashAvail != null && flashAvail;
            runOnUiThread(() -> torchButton.setVisibility(hasFlash ? View.VISIBLE : View.INVISIBLE));

            StreamConfigurationMap map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
            Size analysisSize = new Size(960, 720);
            if (map != null) {
                Size[] texSizes = map.getOutputSizes(SurfaceTexture.class);
                if (texSizes != null && texSizes.length > 0) {
                    previewSize = pickBestSize(texSizes, 1280, 720);
                }
                Size[] yuvSizes = map.getOutputSizes(ImageFormat.YUV_420_888);
                if (yuvSizes != null && yuvSizes.length > 0) {
                    analysisSize = pickBestSize(yuvSizes, 960, 720);
                }
            }
            runOnUiThread(() -> configureTransform(viewWidth, viewHeight));

            imageReader = ImageReader.newInstance(
                    analysisSize.getWidth(), analysisSize.getHeight(), ImageFormat.YUV_420_888, 2);
            imageReader.setOnImageAvailableListener(this::onFrameAvailable, bgHandler);

            mgr.openCamera(cameraId, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice camera) {
                    cameraOpening = false;
                    cameraDevice = camera;
                    createPreviewSession();
                }

                @Override
                public void onDisconnected(CameraDevice camera) {
                    cameraOpening = false;
                    camera.close();
                    cameraDevice = null;
                }

                @Override
                public void onError(CameraDevice camera, int error) {
                    cameraOpening = false;
                    camera.close();
                    cameraDevice = null;
                    runOnUiThread(() -> statusHint.setText("Не удалось запустить камеру (код " + error + ")"));
                }
            }, bgHandler);
        } catch (CameraAccessException | SecurityException e) {
            cameraOpening = false;
            Log.e(TAG, "openCamera failed", e);
            runOnUiThread(() -> statusHint.setText("Не удалось открыть камеру"));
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
        // Camera sensor in portrait has width/height swapped relative to portrait view.
        float camW = previewSize.getHeight();
        float camH = previewSize.getWidth();
        float scaleX = viewWidth / camW;
        float scaleY = viewHeight / camH;
        float scale = Math.max(scaleX, scaleY);
        Matrix matrix = new Matrix();
        matrix.setScale(camW * scale / viewWidth, camH * scale / viewHeight,
                viewWidth * 0.5f, viewHeight * 0.5f);
        previewView.setTransform(matrix);
    }

    private void createPreviewSession() {
        if (cameraDevice == null || imageReader == null || !previewView.isAvailable()) {
            return;
        }
        try {
            SurfaceTexture texture = previewView.getSurfaceTexture();
            texture.setDefaultBufferSize(previewSize.getWidth(), previewSize.getHeight());
            Surface previewSurface = new Surface(texture);
            Surface readerSurface = imageReader.getSurface();

            previewBuilder = cameraDevice.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            previewBuilder.addTarget(previewSurface);
            previewBuilder.addTarget(readerSurface);
            previewBuilder.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            previewBuilder.set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON);

            cameraDevice.createCaptureSession(
                    Arrays.asList(previewSurface, readerSurface),
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession session) {
                            if (cameraDevice == null) {
                                return;
                            }
                            captureSession = session;
                            try {
                                captureSession.setRepeatingRequest(previewBuilder.build(), null, bgHandler);
                            } catch (CameraAccessException e) {
                                Log.e(TAG, "setRepeatingRequest failed", e);
                            }
                        }

                        @Override
                        public void onConfigureFailed(CameraCaptureSession session) {
                            runOnUiThread(() -> statusHint.setText("Не удалось настроить поток камеры"));
                        }
                    },
                    bgHandler);
        } catch (CameraAccessException e) {
            Log.e(TAG, "createPreviewSession failed", e);
        }
    }

    private void toggleTorch() {
        if (!hasFlash || captureSession == null || previewBuilder == null) {
            return;
        }
        torchOn = !torchOn;
        previewBuilder.set(
                CaptureRequest.FLASH_MODE,
                torchOn ? CaptureRequest.FLASH_MODE_TORCH : CaptureRequest.FLASH_MODE_OFF);
        try {
            captureSession.setRepeatingRequest(previewBuilder.build(), null, bgHandler);
            torchButton.setText(torchOn ? "Фонарик вкл" : "Фонарик");
        } catch (CameraAccessException ignored) {
        }
    }

    private void onFrameAvailable(ImageReader reader) {
        Image image = reader.acquireLatestImage();
        if (image == null) {
            return;
        }
        try {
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
            if (yScratch == null || yScratch.length < len) {
                yScratch = new byte[len];
            }
            buf.get(yScratch, 0, len);

            String result = nativeDecodeQrGrayscale(
                    yScratch, image.getWidth(), image.getHeight(), yPlane.getRowStride());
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
        } finally {
            image.close();
        }
    }

    private void closeCamera() {
        cameraOpening = false;
        try {
            if (captureSession != null) {
                captureSession.close();
                captureSession = null;
            }
        } catch (Throwable ignored) {
        }
        try {
            if (cameraDevice != null) {
                cameraDevice.close();
                cameraDevice = null;
            }
        } catch (Throwable ignored) {
        }
        try {
            if (imageReader != null) {
                imageReader.close();
                imageReader = null;
            }
        } catch (Throwable ignored) {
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
