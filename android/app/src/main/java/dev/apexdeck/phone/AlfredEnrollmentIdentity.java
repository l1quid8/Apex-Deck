package dev.apexdeck.phone;

import android.app.KeyguardManager;
import android.content.pm.ApplicationInfo;
import android.os.Build;
import android.os.Looper;
import android.os.PowerManager;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;

import androidx.lifecycle.Lifecycle;

import com.getcapacitor.Bridge;
import com.getcapacitor.BridgeActivity;

import org.bouncycastle.math.ec.rfc8032.Ed25519;

import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import java.security.SecureRandom;
import java.util.Arrays;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** Native-only enrollment storage. No bridge, signing method, or transport key. */
final class AlfredEnrollmentIdentity {
    private static final String PROVIDER = "AndroidKeyStore";
    private static final String ALIAS = "dev.apexdeck.one-alfred.enrollment.v1";
    private static final int IV_BYTES = 12;
    private static final int TAG_BYTES = 16;
    private static final int RECORD_BYTES = IV_BYTES + Ed25519.SECRET_KEY_SIZE + TAG_BYTES;

    private AlfredEnrollmentIdentity() {}

    /** Explicit first enrollment only. Never retry a failed load as creation. */
    static byte[] create(BridgeActivity activity) throws Exception {
        requireAccess(activity);
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) throw new GeneralSecurityException();
        KeyStore store = KeyStore.getInstance(PROVIDER);
        store.load(null);
        if (store.containsAlias(ALIAS)) throw new GeneralSecurityException();
        // Reserve before generating the Keystore key, including across processes.
        // An interrupted write needs recovery and cannot replace an existing key.
        try (FileChannel output = FileChannel.open(location(activity),
                StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE)) {
            KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER);
            generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .setUnlockedDeviceRequired(true)
                    .build());
            ByteBuffer record = ByteBuffer.wrap(newRecord(generator.generateKey(), activity.getPackageName()));
            while (record.hasRemaining()) output.write(record);
            output.force(true);
        }
        return publicKey(activity);
    }

    static byte[] publicKey(BridgeActivity activity) throws Exception {
        requireAccess(activity);
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) throw new GeneralSecurityException();
        KeyStore store = KeyStore.getInstance(PROVIDER);
        store.load(null);
        SecretKey key = (SecretKey) store.getKey(ALIAS, null);
        if (key == null) throw new GeneralSecurityException();
        Path location = location(activity);
        if (Files.size(location) != RECORD_BYTES) throw new GeneralSecurityException();
        byte[] pin = recordPublicKey(key, activity.getPackageName(), Files.readAllBytes(location));
        requireAccess(activity);
        return pin;
    }

    // These helpers can exercise the record format with disposable JVM keys.
    static byte[] newRecord(SecretKey key, String app) throws GeneralSecurityException {
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.ENCRYPT_MODE, key);
        cipher.updateAAD(app.getBytes(StandardCharsets.UTF_8));
        byte[] iv = cipher.getIV();
        if (iv == null || iv.length != IV_BYTES) throw new GeneralSecurityException();
        byte[] seed = new byte[Ed25519.SECRET_KEY_SIZE];
        try {
            Ed25519.generatePrivateKey(new SecureRandom(), seed);
            return ByteBuffer.allocate(RECORD_BYTES).put(iv).put(cipher.doFinal(seed)).array();
        } finally {
            Arrays.fill(seed, (byte) 0);
        }
    }

    static byte[] recordPublicKey(SecretKey key, String app, byte[] record) throws GeneralSecurityException {
        if (record.length != RECORD_BYTES) throw new GeneralSecurityException();
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(TAG_BYTES * 8, record, 0, IV_BYTES));
        cipher.updateAAD(app.getBytes(StandardCharsets.UTF_8));
        byte[] seed = cipher.doFinal(record, IV_BYTES, record.length - IV_BYTES);
        try {
            if (seed.length != Ed25519.SECRET_KEY_SIZE) throw new GeneralSecurityException();
            byte[] pin = new byte[Ed25519.PUBLIC_KEY_SIZE];
            Ed25519.generatePublicKey(seed, 0, pin, 0);
            return pin;
        } finally {
            Arrays.fill(seed, (byte) 0);
        }
    }

    private static Path location(BridgeActivity activity) {
        return activity.getNoBackupFilesDir().toPath().resolve("one-alfred-enrollment-v1.sealed");
    }

    private static void requireAccess(BridgeActivity activity) {
        if (Looper.myLooper() != Looper.getMainLooper()
                || ApexAppInfoPlugin.resolvePackageInfo(activity.getPackageName()) == null
                || (activity.getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0
                || activity.getLifecycle().getCurrentState() != Lifecycle.State.RESUMED
                || !activity.hasWindowFocus() || activity.isFinishing() || activity.isDestroyed()) {
            throw new SecurityException();
        }
        KeyguardManager lock = activity.getSystemService(KeyguardManager.class);
        PowerManager power = activity.getSystemService(PowerManager.class);
        Bridge bridge = activity.getBridge();
        if (lock == null || lock.isDeviceLocked() || lock.isKeyguardLocked()
                || power == null || !power.isInteractive()
                || bridge == null || bridge.getServerUrl() != null
                || !Bridge.DEFAULT_WEB_ASSET_DIR.equals(bridge.getServerBasePath())
                || !"https://localhost".equals(bridge.getLocalUrl())
                || bridge.getWebView() == null || !bridge.getWebView().isShown()) {
            throw new SecurityException();
        }
        String url = bridge.getWebView().getUrl();
        if (!"https://localhost".equals(url) && !"https://localhost/".equals(url)
                && !"https://localhost/index.html".equals(url)) {
            throw new SecurityException();
        }
    }
}
