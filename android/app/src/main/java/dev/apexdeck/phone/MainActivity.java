package dev.apexdeck.phone;

import android.os.Bundle;

import com.getcapacitor.BridgeActivity;

public class MainActivity extends BridgeActivity {
    @Override
    public void onCreate(Bundle savedInstanceState) {
        // Local plugins aren't in capacitor.plugins.json, so they're registered here.
        registerPlugin(ApexRemotePlugin.class);
        registerPlugin(ApexScannerPlugin.class);
        registerPlugin(ApexSshPlugin.class);
        registerPlugin(ApexAppInfoPlugin.class);
        super.onCreate(savedInstanceState);
    }
}
