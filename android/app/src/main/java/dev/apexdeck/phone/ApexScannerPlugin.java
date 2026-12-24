package dev.apexdeck.phone;

import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.media.Image;
import android.util.Size;
import android.view.Gravity;
import android.view.ViewGroup;
import android.widget.Button;
import android.widget.FrameLayout;

import androidx.activity.OnBackPressedCallback;
import androidx.annotation.OptIn;
import androidx.appcompat.app.AppCompatActivity;
import androidx.camera.core.CameraSelector;
import androidx.camera.core.ExperimentalGetImage;
import androidx.camera.core.ImageAnalysis;
import androidx.camera.core.ImageProxy;
import androidx.camera.core.Preview;
import androidx.camera.lifecycle.ProcessCameraProvider;
import androidx.camera.view.PreviewView;
import androidx.core.content.ContextCompat;

import com.getcapacitor.JSObject;
import com.getcapacitor.PermissionState;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.CapacitorPlugin;
import com.getcapacitor.annotation.Permission;
import com.getcapacitor.annotation.PermissionCallback;
import com.google.mlkit.vision.barcode.BarcodeScanner;
import com.google.mlkit.vision.barcode.BarcodeScannerOptions;
import com.google.mlkit.vision.barcode.BarcodeScanning;
import com.google.mlkit.vision.barcode.common.Barcode;
import com.google.mlkit.vision.common.InputImage;

import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Scans one QR code with the camera and resolves {text}, or rejects
 * "cancelled", "denied", "busy", or "no_camera". CameraX for the preview,
 * ML Kit for the decode.
 *
 * Mirrors iphone/ApexRemote/Sources/ApexRemote/ApexScannerPlugin.swift.
 */
@CapacitorPlugin(
        name = "ApexScanner",
        permissions = {@Permission(alias = "camera", strings = {Manifest.permission.CAMERA})})
public class ApexScannerPlugin extends Plugin {

    private static final String CAMERA = "camera";

    private final Object lock = new Object();
    /** The scan on screen. Anything that arrives for another call is late, and ignored. */
    private PluginCall activeCall;
    private FrameLayout overlay;
    private ProcessCameraProvider provider;
    private ExecutorService analysis;
    private BarcodeScanner scanner;
    private OnBackPressedCallback back;

    @PluginMethod
    public void scan(PluginCall call) {
        synchronized (lock) {
            if (activeCall != null) {
                call.reject("busy");
                return;
            }
            activeCall = call;
        }
        if (getPermissionState(CAMERA) != PermissionState.GRANTED) {
            requestPermissionForAlias(CAMERA, call, "cameraPermission");
            return;
        }
        present(call);
    }

    @PermissionCallback
    private void cameraPermission(PluginCall call) {
        if (getPermissionState(CAMERA) == PermissionState.GRANTED) {
            present(call);
        } else {
            finish("denied", null, call);
        }
    }

    private void present(PluginCall call) {
        AppCompatActivity activity = getActivity();
        if (activity == null || activity.isFinishing() || activity.isDestroyed()) {
            finish("cancelled", null, call);
            return;
        }
        if (!activity.getPackageManager().hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) {
            finish("error", "no_camera", call);
            return;
        }
        activity.runOnUiThread(() -> {
            if (!isActive(call)) return;
            if (activity.isFinishing() || activity.isDestroyed()) {
                finish("cancelled", null, call);
                return;
            }
            FrameLayout root = new FrameLayout(activity);
            root.setBackgroundColor(Color.BLACK);

            PreviewView preview = new PreviewView(activity);
            root.addView(preview, new FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));

            Button cancel = new Button(activity);
            cancel.setText("Cancel");
            cancel.setOnClickListener(v -> finish("cancelled", null, call));
            FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(
                    dp(100), dp(44), Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL);
            params.bottomMargin = dp(32);
            root.addView(cancel, params);

            activity.addContentView(root, new ViewGroup.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
            overlay = root;
            // Android 16 sends no Back key event to apps that target it. Added
            // after the App plugin's callback, so this one runs first.
            back = new OnBackPressedCallback(true) {
                @Override
                public void handleOnBackPressed() {
                    finish("cancelled", null, call);
                }
            };
            activity.getOnBackPressedDispatcher().addCallback(activity, back);
            start(activity, preview, call);
        });
    }

    private void start(Activity activity, PreviewView preview, PluginCall call) {
        analysis = Executors.newSingleThreadExecutor();
        BarcodeScanner reader = BarcodeScanning.getClient(
                new BarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build());
        scanner = reader;
        ProcessCameraProvider.getInstance(activity).addListener(() -> {
            if (!isActive(call)) return;
            if (activity.isFinishing() || activity.isDestroyed()) {
                finish("cancelled", null, call);
                return;
            }
            try {
                provider = ProcessCameraProvider.getInstance(activity).get();
                Preview view = new Preview.Builder().build();
                view.setSurfaceProvider(preview.getSurfaceProvider());
                ImageAnalysis frames = new ImageAnalysis.Builder()
                        .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                        .setTargetResolution(new Size(1280, 720))
                        .build();
                frames.setAnalyzer(analysis, proxy -> decode(proxy, reader, call));
                provider.unbindAll();
                provider.bindToLifecycle(getActivity(), CameraSelector.DEFAULT_BACK_CAMERA, view, frames);
            } catch (Exception e) {
                finish("error", "no_camera", call);
            }
        }, ContextCompat.getMainExecutor(activity));
    }

    @OptIn(markerClass = ExperimentalGetImage.class)
    private void decode(ImageProxy proxy, BarcodeScanner reader, PluginCall call) {
        if (!isActive(call)) {
            proxy.close();
            return;
        }
        Image mediaImage = proxy.getImage();
        if (mediaImage == null) {
            proxy.close();
            return;
        }
        InputImage image = InputImage.fromMediaImage(mediaImage, proxy.getImageInfo().getRotationDegrees());
        reader.process(image)
                .addOnSuccessListener(barcodes -> {
                    for (Barcode barcode : barcodes) {
                        String text = barcode.getRawValue();
                        if (text != null) {
                            finish("ok", text, call);
                            return;
                        }
                    }
                })
                .addOnCompleteListener(done -> proxy.close());
    }

    private boolean isActive(PluginCall call) {
        synchronized (lock) {
            return activeCall == call;
        }
    }

    /** Answers at most once, releases camera resources, and removes the overlay. */
    private void finish(String outcome, String text, PluginCall call) {
        synchronized (lock) {
            if (call == null || activeCall != call) return;
            activeCall = null;
        }
        releaseResources();
        switch (outcome) {
            case "ok": {
                JSObject out = new JSObject();
                out.put("text", text);
                call.resolve(out);
                break;
            }
            case "denied":
                call.reject("denied");
                break;
            case "error":
                call.reject(text == null ? "camera_unavailable" : text);
                break;
            default:
                call.reject("cancelled");
        }
    }

    private void releaseResources() {
        ProcessCameraProvider activeProvider = provider;
        ExecutorService activeAnalysis = analysis;
        BarcodeScanner activeScanner = scanner;
        FrameLayout activeOverlay = overlay;
        OnBackPressedCallback activeBack = back;
        provider = null;
        analysis = null;
        scanner = null;
        overlay = null;
        back = null;

        if (activeAnalysis != null) activeAnalysis.shutdown();
        if (activeScanner != null) activeScanner.close();

        Activity activity = getActivity();
        Runnable detach = () -> {
            if (activeBack != null) activeBack.remove();
            if (activeProvider != null) activeProvider.unbindAll();
            if (activeOverlay != null && activeOverlay.getParent() instanceof ViewGroup) {
                ((ViewGroup) activeOverlay.getParent()).removeView(activeOverlay);
            }
        };
        if (activity != null && !activity.isDestroyed()) {
            activity.runOnUiThread(detach);
        } else {
            detach.run();
        }
    }

    @Override
    protected void handleOnDestroy() {
        PluginCall call;
        synchronized (lock) {
            call = activeCall;
        }
        if (call != null) {
            finish("cancelled", null, call);
        } else {
            releaseResources();
        }
        super.handleOnDestroy();
    }

    private int dp(int value) {
        return Math.round(value * getContext().getResources().getDisplayMetrics().density);
    }
}
