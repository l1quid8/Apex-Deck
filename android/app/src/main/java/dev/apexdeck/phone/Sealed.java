package dev.apexdeck.phone;

import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;

import java.security.KeyStore;
import java.security.SecureRandom;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * Seals saved text with a key the Android Keystore holds, so a password or a
 * private key is never on disk in the clear. The Keystore key itself never
 * leaves the device.
 *
 * The output is base64 of a 12-byte random IV followed by the AES-GCM body. A
 * value that won't open (a restored backup, or a Keystore reset) throws, and
 * the caller asks the person to save it again.
 */
final class Sealed {

    private static final String KEYSTORE = "AndroidKeyStore";
    private static final String KEY_ALIAS = "dev.apexdeck.ssh.seal";
    private static final int GCM_TAG_BITS = 128;
    private static final int IV_BYTES = 12;

    private Sealed() {}

    static String seal(String text) throws Exception {
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        // The Keystore picks the IV when encrypting, so it is read back after.
        cipher.init(Cipher.ENCRYPT_MODE, key());
        byte[] body = cipher.doFinal(text.getBytes("UTF-8"));
        byte[] iv = cipher.getIV();
        byte[] packed = new byte[IV_BYTES + body.length];
        System.arraycopy(iv, 0, packed, 0, IV_BYTES);
        System.arraycopy(body, 0, packed, IV_BYTES, body.length);
        return Base64.encodeToString(packed, Base64.NO_WRAP);
    }

    static String open(String sealed) throws Exception {
        byte[] packed = Base64.decode(sealed, Base64.NO_WRAP);
        if (packed.length <= IV_BYTES) {
            throw new IllegalStateException("The saved sign-in is damaged.");
        }
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.DECRYPT_MODE, key(), new GCMParameterSpec(GCM_TAG_BITS, packed, 0, IV_BYTES));
        return new String(cipher.doFinal(packed, IV_BYTES, packed.length - IV_BYTES), "UTF-8");
    }

    private static SecretKey key() throws Exception {
        KeyStore store = KeyStore.getInstance(KEYSTORE);
        store.load(null);
        if (!store.containsAlias(KEY_ALIAS)) {
            KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE);
            generator.init(new KeyGenParameterSpec.Builder(KEY_ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build());
            generator.generateKey();
        }
        return (SecretKey) store.getKey(KEY_ALIAS, null);
    }
}
