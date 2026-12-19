package ru.nexys.ymrust;

import android.app.Activity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.util.TypedValue;
import android.view.Gravity;
import android.widget.FrameLayout;
import android.widget.TextView;

/**
 * Lightweight opaque OLED Activity that requests a single Android runtime permission
 * (e.g. POST_NOTIFICATIONS on Android 13+, CAMERA) and reports the result to Rust via JNI.
 * Finishes only after onResume() so the system GrantPermissionsActivity transition completes
 * before returning focus/surface to MakepadActivity.
 */
public class NoctunePermissionActivity extends Activity {
    public static final String EXTRA_PERMISSION = "noctune_permission";
    public static final String EXTRA_FALLBACK_SETTINGS = "noctune_fallback_settings";
    private static final int REQ_PERMISSION = 4101;

    private String permission;
    private boolean fallbackSettings;
    private boolean rationaleBefore;
    private boolean pendingFinish;
    private boolean finishScheduled;
    private final Handler mainHandler = new Handler(Looper.getMainLooper());

    private static native void nativeOnPermissionResult(String permission, int granted);

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.LOLLIPOP) {
            getWindow().setStatusBarColor(0xFF08080A);
            getWindow().setNavigationBarColor(0xFF08080A);
        }
        FrameLayout root = new FrameLayout(this);
        root.setBackgroundColor(0xFF08080A);
        TextView hint = new TextView(this);
        hint.setText("Запрос разрешения…");
        hint.setTextColor(Color.parseColor("#8A8680"));
        hint.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT, FrameLayout.LayoutParams.WRAP_CONTENT);
        lp.gravity = Gravity.CENTER;
        root.addView(hint, lp);
        setContentView(root);

        permission = getIntent().getStringExtra(EXTRA_PERMISSION);
        fallbackSettings = getIntent().getBooleanExtra(EXTRA_FALLBACK_SETTINGS, false);
        if (permission == null || permission.isEmpty()) {
            scheduleFinish();
            return;
        }
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) {
            report(true);
            scheduleFinish();
            return;
        }
        if ("android.permission.POST_NOTIFICATIONS".equals(permission)
                && Build.VERSION.SDK_INT < 33) {
            report(true);
            scheduleFinish();
            return;
        }
        if (checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) {
            report(true);
            scheduleFinish();
            return;
        }
        rationaleBefore = shouldShowRequestPermissionRationale(permission);
        requestPermissions(new String[]{permission}, REQ_PERMISSION);
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (pendingFinish && !finishScheduled) {
            finishScheduled = true;
            mainHandler.postDelayed(() -> {
                if (!isFinishing()) {
                    finish();
                }
            }, 180);
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] grantResults) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults);
        if (requestCode != REQ_PERMISSION) {
            scheduleFinish();
            return;
        }
        boolean granted = grantResults != null
                && grantResults.length > 0
                && grantResults[0] == PackageManager.PERMISSION_GRANTED;
        report(granted);
        if (!granted && fallbackSettings && Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            boolean rationaleAfter = shouldShowRequestPermissionRationale(permission);
            // If Android didn't show a dialog (permanently denied), open system settings directly.
            if (!rationaleBefore && !rationaleAfter) {
                openSystemPermissionSettings();
            }
        }
        scheduleFinish();
    }

    private void openSystemPermissionSettings() {
        try {
            Intent intent;
            if ("android.permission.POST_NOTIFICATIONS".equals(permission)
                    && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                intent = new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS);
                intent.putExtra(Settings.EXTRA_APP_PACKAGE, getPackageName());
            } else {
                intent = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS);
                intent.setData(Uri.fromParts("package", getPackageName(), null));
            }
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            startActivity(intent);
        } catch (Throwable ignored) {
        }
    }

    private void report(boolean granted) {
        try {
            nativeOnPermissionResult(permission, granted ? 1 : 0);
        } catch (UnsatisfiedLinkError ignored) {
        }
    }

    private void scheduleFinish() {
        pendingFinish = true;
    }
}
