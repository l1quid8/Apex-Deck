package dev.apexdeck.phone;

import org.junit.Test;

import java.security.GeneralSecurityException;
import java.util.Arrays;

import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;

import static dev.apexdeck.phone.AlfredEnrollmentIdentity.newRecord;
import static dev.apexdeck.phone.AlfredEnrollmentIdentity.recordPublicKey;
import static org.junit.Assert.*;

public class AlfredEnrollmentIdentityTest {
    private static final String APP = ApexAppInfoPlugin.STABLE_PACKAGE;

    private static SecretKey disposableKey() throws GeneralSecurityException {
        KeyGenerator generator = KeyGenerator.getInstance("AES");
        generator.init(256);
        return generator.generateKey();
    }

    @Test
    public void reopensTheSameEd25519IdentityAndSeparatesInstallations() throws Exception {
        SecretKey key = disposableKey();
        byte[] record = newRecord(key, APP);
        byte[] pin = recordPublicKey(key, APP, record);
        assertEquals(32, pin.length);
        assertArrayEquals(pin, recordPublicKey(key, APP, record.clone()));
        assertFalse(Arrays.equals(pin, recordPublicKey(key, APP, newRecord(key, APP))));
        assertThrows(GeneralSecurityException.class, () -> recordPublicKey(disposableKey(), APP, record));
        assertThrows(GeneralSecurityException.class, () ->
                recordPublicKey(key, ApexAppInfoPlugin.NIGHTLY_PACKAGE, record));
    }

    @Test
    public void rejectsChangedIvBodyTagAndLength() throws Exception {
        SecretKey key = disposableKey();
        byte[] record = newRecord(key, APP);
        for (int offset : new int[] { 0, 12, record.length - 1 }) {
            byte[] changed = record.clone();
            changed[offset] ^= 1;
            assertThrows(GeneralSecurityException.class, () -> recordPublicKey(key, APP, changed));
        }
        for (int length : new int[] { 0, record.length - 1, record.length + 1 }) {
            assertThrows(GeneralSecurityException.class, () ->
                    recordPublicKey(key, APP, Arrays.copyOf(record, length)));
        }
    }
}
