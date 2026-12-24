package dev.apexdeck.phone;

import org.junit.Test;

import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

public class SealedPrefixTest {

    @Test
    public void rejectsLegacyAndEmptyBlobs() {
        assertFalse(Sealed.isProtectedBlob(null));
        assertFalse(Sealed.isProtectedBlob(""));
        assertFalse(Sealed.isProtectedBlob("v2:"));
        assertFalse(Sealed.isProtectedBlob("AQIDBAUGBwgJCgsMDQ4PEA=="));
        assertFalse(Sealed.isProtectedBlob("v1:AQIDBAUGBwgJCgsMDQ4PEA=="));
    }

    @Test
    public void acceptsPrefixedV2Blob() {
        assertTrue(Sealed.isProtectedBlob("v2:AQIDBAUGBwgJCgsMDQ4PEA=="));
    }
}
