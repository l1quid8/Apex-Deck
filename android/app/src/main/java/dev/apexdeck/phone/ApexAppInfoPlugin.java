package dev.apexdeck.phone;

import android.content.Context;

import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.CapacitorPlugin;

/**
 * Exposes the installed Android application identity (package ID, channel,
 * display name, URL scheme, and push topic) to JS.
 *
 * Mirrors ApexAppInfoPlugin in iphone/App/App/SceneDelegate.swift. Only
 * dev.apexdeck.phone (stable) and dev.apexdeck.phone.nightly (nightly) are
 * recognized; unknown package names are rejected so SSH bootstrap fails closed
 * rather than defaulting to Stable.
 */
@CapacitorPlugin(name = "ApexAppInfo")
public class ApexAppInfoPlugin extends Plugin {

    static final String STABLE_PACKAGE = "dev.apexdeck.phone";
    static final String NIGHTLY_PACKAGE = "dev.apexdeck.phone.nightly";

    static final class ChannelInfo {
        final String bundleId;
        final String channel;
        final String displayName;
        final String urlScheme;
        final String pushTopic;

        ChannelInfo(String bundleId, String channel, String displayName, String urlScheme, String pushTopic) {
            this.bundleId = bundleId;
            this.channel = channel;
            this.displayName = displayName;
            this.urlScheme = urlScheme;
            this.pushTopic = pushTopic;
        }
    }

    /**
     * Derives the verified app identity strictly from the installed package
     * name. Returns null for null, empty, or unrecognized package names.
     */
    static ChannelInfo resolvePackageInfo(String packageName) {
        if (STABLE_PACKAGE.equals(packageName)) {
            return new ChannelInfo(
                    STABLE_PACKAGE,
                    "stable",
                    "Apex Deck",
                    "apexdeck",
                    STABLE_PACKAGE
            );
        }
        if (NIGHTLY_PACKAGE.equals(packageName)) {
            return new ChannelInfo(
                    NIGHTLY_PACKAGE,
                    "nightly",
                    "Deck Nightly",
                    "apexdeck-nightly",
                    NIGHTLY_PACKAGE
            );
        }
        return null;
    }

    @PluginMethod
    public void getInfo(PluginCall call) {
        Context context = getContext();
        String packageName = context == null ? null : context.getPackageName();
        ChannelInfo info = resolvePackageInfo(packageName);
        if (info == null) {
            call.reject("Unknown app package identity.");
            return;
        }
        JSObject out = new JSObject();
        out.put("bundleId", info.bundleId);
        out.put("channel", info.channel);
        out.put("displayName", info.displayName);
        out.put("urlScheme", info.urlScheme);
        out.put("pushTopic", info.pushTopic);
        call.resolve(out);
    }
}
