package dev.apexdeck.phone;

import org.junit.Test;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;

public class ApexAppInfoPluginTest {

    @Test
    public void stablePackageResolvesStableIdentity() {
        ApexAppInfoPlugin.ChannelInfo info = ApexAppInfoPlugin.resolvePackageInfo("dev.apexdeck.phone");
        assertNotNull(info);
        assertEquals("dev.apexdeck.phone", info.bundleId);
        assertEquals("stable", info.channel);
        assertEquals("Apex Deck", info.displayName);
        assertEquals("apexdeck", info.urlScheme);
        assertEquals("dev.apexdeck.phone", info.pushTopic);
    }

    @Test
    public void nightlyPackageResolvesNightlyIdentity() {
        ApexAppInfoPlugin.ChannelInfo info = ApexAppInfoPlugin.resolvePackageInfo("dev.apexdeck.phone.nightly");
        assertNotNull(info);
        assertEquals("dev.apexdeck.phone.nightly", info.bundleId);
        assertEquals("nightly", info.channel);
        assertEquals("Deck Nightly", info.displayName);
        assertEquals("apexdeck-nightly", info.urlScheme);
        assertEquals("dev.apexdeck.phone.nightly", info.pushTopic);
    }

    @Test
    public void unknownOrMalformedPackagesAreRejected() {
        assertNull(ApexAppInfoPlugin.resolvePackageInfo(null));
        assertNull(ApexAppInfoPlugin.resolvePackageInfo(""));
        assertNull(ApexAppInfoPlugin.resolvePackageInfo("dev.apexdeck.phone.beta"));
        assertNull(ApexAppInfoPlugin.resolvePackageInfo("dev.apexdeck.phone.nightly.extra"));
        assertNull(ApexAppInfoPlugin.resolvePackageInfo("com.example.dev.apexdeck.phone"));
        assertNull(ApexAppInfoPlugin.resolvePackageInfo("dev.apexdeck.phone "));
    }
}
