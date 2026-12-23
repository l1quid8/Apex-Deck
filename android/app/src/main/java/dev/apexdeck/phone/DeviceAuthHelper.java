package dev.apexdeck.phone;

import android.os.Build;
import android.os.Handler;
import android.os.Looper;

import androidx.annotation.NonNull;
import androidx.biometric.BiometricManager;
import androidx.biometric.BiometricPrompt;
import androidx.core.content.ContextCompat;
import androidx.fragment.app.FragmentActivity;

import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;

import javax.crypto.Cipher;

/**
 * Coordinates a single active system BiometricPrompt at a time, binding each
 * prompt to a monotonic request ID so cancelled, expired, or superseded
 * callbacks can never disclose a secret or overwrite a newer request.
 *
 * Shared building block for saved SSH sign-ins and the follow-up ApexLock
 * native privacy cover.
 */
final class DeviceAuthHelper {

    interface CryptoCallback {
        void onSucceeded(Cipher authenticatedCipher);
        void onError(String message, boolean cancelled);
    }

    private static final Handler MAIN = new Handler(Looper.getMainLooper());

    private final AtomicLong nextRequestId = new AtomicLong(1);
    private final Object stateLock = new Object();
    private ActiveRequest active;
    private volatile boolean destroyed;

    private static final class ActiveRequest {
        final long id;
        final AtomicBoolean completed = new AtomicBoolean(false);
        final CryptoCallback callback;
        BiometricPrompt prompt;

        ActiveRequest(long id, CryptoCallback callback) {
            this.id = id;
            this.callback = callback;
        }
    }

    /**
     * Authenticators supported by the OS for per-use Keystore CryptoObject
     * operations. API 30+ supports strong biometrics or device credential with
     * timeout 0. API 26-29 BiometricPrompt + CryptoObject requires strong
     * biometric authentication with a negative button.
     */
    static int allowedAuthenticators() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            return BiometricManager.Authenticators.BIOMETRIC_STRONG
                    | BiometricManager.Authenticators.DEVICE_CREDENTIAL;
        }
        return BiometricManager.Authenticators.BIOMETRIC_STRONG;
    }

    /** Returns null when authentication is available, or a user-facing reason when not. */
    static String availabilityError(FragmentActivity activity) {
        if (activity == null || activity.isFinishing() || activity.isDestroyed()) {
            return "The app isn't ready to ask for your screen lock. Try again.";
        }
        BiometricManager manager = BiometricManager.from(activity);
        int status = manager.canAuthenticate(allowedAuthenticators());
        switch (status) {
            case BiometricManager.BIOMETRIC_SUCCESS:
                return null;
            case BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED:
                return Build.VERSION.SDK_INT >= Build.VERSION_CODES.R
                        ? "Turn on a screen lock or biometric in Android Settings to save sign-ins."
                        : "Enroll a fingerprint or strong biometric in Android Settings to save sign-ins on this Android version.";
            case BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE:
            case BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE:
            case BiometricManager.BIOMETRIC_ERROR_SECURITY_UPDATE_REQUIRED:
            case BiometricManager.BIOMETRIC_ERROR_UNSUPPORTED:
            default:
                return "Screen lock authentication isn't available on this phone. Enter your sign-in manually.";
        }
    }

    void authenticateCrypto(
            FragmentActivity activity,
            String title,
            String subtitle,
            Cipher cipher,
            CryptoCallback callback
    ) {
        if (destroyed) {
            callback.onError("Authentication was cancelled.", true);
            return;
        }
        String unavailable = availabilityError(activity);
        if (unavailable != null) {
            callback.onError(unavailable, false);
            return;
        }
        long id = nextRequestId.getAndIncrement();
        ActiveRequest request = new ActiveRequest(id, callback);
        ActiveRequest previous;
        synchronized (stateLock) {
            if (destroyed) {
                callback.onError("Authentication was cancelled.", true);
                return;
            }
            previous = active;
            active = request;
        }
        // Reject any superseded caller immediately so it can never hang, and
        // cancel its prompt on the main thread.
        if (previous != null) {
            finishError(previous, "Authentication was replaced by a newer request.", true);
            MAIN.post(() -> {
                BiometricPrompt oldPrompt = previous.prompt;
                if (oldPrompt != null) {
                    try {
                        oldPrompt.cancelAuthentication();
                    } catch (Exception ignored) {
                        // Prompt was already dismissed.
                    }
                }
            });
        }

        MAIN.post(() -> {
            if (destroyed || request.completed.get() || !isActive(request.id)) {
                finishError(request, "Authentication was cancelled.", true);
                return;
            }
            if (activity.isFinishing() || activity.isDestroyed()) {
                clearIfActive(request.id);
                finishError(request, "The app closed before authentication finished.", true);
                return;
            }
            BiometricPrompt.AuthenticationCallback authCallback = new BiometricPrompt.AuthenticationCallback() {
                @Override
                public void onAuthenticationSucceeded(@NonNull BiometricPrompt.AuthenticationResult result) {
                    if (destroyed || !clearIfActive(request.id)) {
                        return;
                    }
                    BiometricPrompt.CryptoObject obj = result.getCryptoObject();
                    Cipher authed = obj == null ? null : obj.getCipher();
                    if (authed == null) {
                        finishError(request, "Authentication didn't unlock the saved sign-in.", false);
                        return;
                    }
                    if (request.completed.compareAndSet(false, true)) {
                        request.callback.onSucceeded(authed);
                    }
                }

                @Override
                public void onAuthenticationError(int errorCode, @NonNull CharSequence errString) {
                    if (!clearIfActive(request.id)) {
                        return;
                    }
                    boolean cancelled = errorCode == BiometricPrompt.ERROR_USER_CANCELED
                            || errorCode == BiometricPrompt.ERROR_NEGATIVE_BUTTON
                            || errorCode == BiometricPrompt.ERROR_CANCELED;
                    String message = cancelled
                            ? "Authentication was cancelled."
                            : (errString.length() > 0 ? errString.toString() : "Authentication failed.");
                    finishError(request, message, cancelled);
                }

                @Override
                public void onAuthenticationFailed() {
                    // System prompt stays open and lets the user retry.
                }
            };

            try {
                BiometricPrompt prompt = new BiometricPrompt(
                        activity,
                        ContextCompat.getMainExecutor(activity),
                        authCallback
                );
                request.prompt = prompt;

                BiometricPrompt.PromptInfo.Builder builder = new BiometricPrompt.PromptInfo.Builder()
                        .setTitle(title)
                        .setSubtitle(subtitle)
                        .setConfirmationRequired(false);
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    builder.setAllowedAuthenticators(allowedAuthenticators());
                } else {
                    builder.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG);
                    builder.setNegativeButtonText("Cancel");
                }
                prompt.authenticate(builder.build(), new BiometricPrompt.CryptoObject(cipher));
            } catch (Exception e) {
                if (clearIfActive(request.id)) {
                    finishError(request, "Couldn't open the authentication prompt. Enter your sign-in manually.", false);
                }
            }
        });
    }

    /** Cancels any active prompt during teardown so callbacks cannot leak or fire late. */
    void destroy() {
        destroyed = true;
        ActiveRequest current;
        synchronized (stateLock) {
            current = active;
            active = null;
        }
        if (current != null) {
            finishError(current, "Authentication was cancelled.", true);
            MAIN.post(() -> {
                BiometricPrompt prompt = current.prompt;
                if (prompt != null) {
                    try {
                        prompt.cancelAuthentication();
                    } catch (Exception ignored) {
                        // Already gone.
                    }
                }
            });
        }
    }

    private boolean isActive(long id) {
        synchronized (stateLock) {
            return active != null && active.id == id;
        }
    }

    private boolean clearIfActive(long id) {
        synchronized (stateLock) {
            if (active != null && active.id == id) {
                active = null;
                return true;
            }
            return false;
        }
    }

    private static void finishError(ActiveRequest request, String message, boolean cancelled) {
        if (request.completed.compareAndSet(false, true)) {
            request.callback.onError(message, cancelled);
        }
    }
}
