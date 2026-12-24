package dev.apexdeck.phone;

import android.os.Build;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyPermanentlyInvalidatedException;
import android.security.keystore.KeyProperties;
import android.util.Base64;

import java.nio.charset.StandardCharsets;
import java.security.KeyStore;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * Seals saved SSH sign-ins with an authentication-required Android Keystore
 * AES-256-GCM key so every save and read requires a live biometric or screen
 * lock prompt bound to that exact CryptoObject.
 *
 * Uses a distinct Keystore alias ("dev.apexdeck.ssh.seal.auth") from both
 * ApexRemote's endpoint identity ("dev.apexdeck.remote.identity.seal") and
 * the legacy unprotected SSH alias ("dev.apexdeck.ssh.seal"). Legacy blobs
 * without the "v2:" prefix are rejected and never read without authentication.
 */
final class Sealed {

    static final String PREFIX_V2 = "v2:";
    private static final String KEYSTORE = "AndroidKeyStore";
    private static final String KEY_ALIAS = "dev.apexdeck.ssh.seal.auth";
    private static final int GCM_TAG_BITS = 128;
    private static final int IV_BYTES = 12;
    private static final Object KEY_LOCK = new Object();

    private Sealed() {}

    static boolean isProtectedBlob(String value) {
        return value != null && value.startsWith(PREFIX_V2) && value.length() > PREFIX_V2.length();
    }

    /**
     * Initializes an encryption cipher backed by the auth-required Keystore
     * key. If the key was permanently invalidated by a biometric/lock change
     * during an explicit save, regenerates the key so the new sign-in can be
     * stored (old entries remain unreadable until forgotten and re-saved).
     */
    static Cipher prepareEncryptCipher() throws Exception {
        synchronized (KEY_LOCK) {
            SecretKey key = getOrCreateKey(false);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            try {
                cipher.init(Cipher.ENCRYPT_MODE, key);
                return cipher;
            } catch (KeyPermanentlyInvalidatedException invalidated) {
                key = getOrCreateKey(true);
                cipher = Cipher.getInstance("AES/GCM/NoPadding");
                cipher.init(Cipher.ENCRYPT_MODE, key);
                return cipher;
            }
        }
    }

    /**
     * Validates the v2 prefix and initializes a decryption cipher backed by
     * the auth-required Keystore key. Never attempts to decrypt legacy
     * unprotected blobs.
     */
    static Cipher prepareDecryptCipher(String sealed) throws Exception {
        if (!isProtectedBlob(sealed)) {
            throw new IllegalStateException("This saved sign-in predates device-lock protection. Forget it and save it again, or enter it manually.");
        }
        byte[] packed = Base64.decode(sealed.substring(PREFIX_V2.length()), Base64.NO_WRAP);
        if (packed.length <= IV_BYTES) {
            throw new IllegalStateException("The saved sign-in is damaged.");
        }
        synchronized (KEY_LOCK) {
            SecretKey key = getExistingKey();
            if (key == null) {
                throw new IllegalStateException("This sign-in's protection key isn't available on this phone. Forget it and save it again.");
            }
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(GCM_TAG_BITS, packed, 0, IV_BYTES));
            return cipher;
        }
    }

    static String finishEncrypt(Cipher authenticatedCipher, String text) throws Exception {
        byte[] body = authenticatedCipher.doFinal(text.getBytes(StandardCharsets.UTF_8));
        byte[] iv = authenticatedCipher.getIV();
        if (iv == null || iv.length != IV_BYTES) {
            throw new IllegalStateException("The Keystore returned an unexpected IV.");
        }
        byte[] packed = new byte[IV_BYTES + body.length];
        System.arraycopy(iv, 0, packed, 0, IV_BYTES);
        System.arraycopy(body, 0, packed, IV_BYTES, body.length);
        return PREFIX_V2 + Base64.encodeToString(packed, Base64.NO_WRAP);
    }

    static String finishDecrypt(Cipher authenticatedCipher, String sealed) throws Exception {
        if (!isProtectedBlob(sealed)) {
            throw new IllegalStateException("This saved sign-in predates device-lock protection.");
        }
        byte[] packed = Base64.decode(sealed.substring(PREFIX_V2.length()), Base64.NO_WRAP);
        if (packed.length <= IV_BYTES) {
            throw new IllegalStateException("The saved sign-in is damaged.");
        }
        byte[] plain = authenticatedCipher.doFinal(packed, IV_BYTES, packed.length - IV_BYTES);
        return new String(plain, StandardCharsets.UTF_8);
    }

    private static SecretKey getExistingKey() throws Exception {
        KeyStore store = KeyStore.getInstance(KEYSTORE);
        store.load(null);
        if (!store.containsAlias(KEY_ALIAS)) {
            return null;
        }
        return (SecretKey) store.getKey(KEY_ALIAS, null);
    }

    private static SecretKey getOrCreateKey(boolean replace) throws Exception {
        KeyStore store = KeyStore.getInstance(KEYSTORE);
        store.load(null);
        if (replace && store.containsAlias(KEY_ALIAS)) {
            store.deleteEntry(KEY_ALIAS);
        }
        if (!store.containsAlias(KEY_ALIAS)) {
            KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE);
            KeyGenParameterSpec.Builder builder = new KeyGenParameterSpec.Builder(
                    KEY_ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT
            )
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .setUserAuthenticationRequired(true)
                    .setInvalidatedByBiometricEnrollment(true);

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                builder.setUserAuthenticationParameters(
                        0,
                        KeyProperties.AUTH_BIOMETRIC_STRONG | KeyProperties.AUTH_DEVICE_CREDENTIAL
                );
            } else {
                builder.setUserAuthenticationValidityDurationSeconds(-1);
            }
            generator.init(builder.build());
            generator.generateKey();
        }
        return (SecretKey) store.getKey(KEY_ALIAS, null);
    }
}
