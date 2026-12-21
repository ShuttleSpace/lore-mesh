package com.loremesh.lospike;

import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.provider.DocumentsContract;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Log;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;
import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.security.KeyStore;
import java.util.Base64;

public class MainActivity extends Activity {
    static { System.loadLibrary("lospike"); }
    private static final String TAG = "LoSpike";
    private static final String ALIAS = "lospike_aes";

    private native int nativeProbe();
    private native int nativeStageKill();
    private native int nativeRecover();
    private native int nativeReadState();

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        String mode = getIntent().getStringExtra("mode");
        Log.i(TAG, "START mode=" + mode + " pid=" + android.os.Process.myPid() + " uid=" + android.os.Process.myUid());
        if ("saf".equals(mode)) {
            Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("*/*");
            startActivityForResult(i, 41);
            return;
        }
        if ("safcreate".equals(mode)) {
            Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT);
            i.addCategory(Intent.CATEGORY_OPENABLE);
            i.setType("text/plain");
            i.putExtra(Intent.EXTRA_TITLE, "lospike-saf.txt");
            startActivityForResult(i, 42);
            return;
        }
        if ("kill".equals(mode)) {
            int r = nativeStageKill();
            Log.i(TAG, "KILL_STAGE result=" + r + " pid=" + android.os.Process.myPid());
            new Thread(() -> {
                try { Thread.sleep(300); } catch (Exception e) {}
                android.os.Process.killProcess(android.os.Process.myPid());
            }).start();
            return;
        }
        if ("safrevoke".equals(mode)) {
            String stored = getSharedPreferences("lospike", MODE_PRIVATE).getString("saf_uri", null);
            if (stored == null) { Log.e(TAG, "SAF_REVOKE no_uri"); return; }
            Uri uri = Uri.parse(stored);
            try {
                getContentResolver().releasePersistableUriPermission(uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
                Log.i(TAG, "SAF_REVOKE released=1 uri=" + uri);
            } catch (Exception e) {
                Log.e(TAG, "SAF_REVOKE_EXCEPTION " + e, e);
                return;
            }
            try (InputStream is = getContentResolver().openInputStream(uri)) {
                Log.i(TAG, "SAF_AFTER_REVOKE result=allowed");
            } catch (SecurityException e) {
                Log.i(TAG, "SAF_AFTER_REVOKE result=denied " + e.getClass().getSimpleName());
            } catch (Exception e) {
                Log.i(TAG, "SAF_AFTER_REVOKE result=error " + e);
            }
            return;
        }
        boolean ok = true;
        int rec = nativeRecover();
        Log.i(TAG, "RECOVERY result=" + rec + " state=" + nativeReadState());
        if ("recover".equals(mode)) ok &= rec == 1;
        else ok &= rec == 1 || rec == -1;
        int probe = nativeProbe();
        Log.i(TAG, "JNI_PROBE result=" + probe);
        ok &= probe == 1;
        Log.i(TAG, "SANDBOX filesDir=" + getFilesDir().getAbsolutePath() + " uid=" + android.os.Process.myUid());
        boolean externalDenied;
        try {
            File f = new File("/sdcard/lospike-denied.txt");
            new FileOutputStream(f).write("x".getBytes());
            externalDenied = false;
        } catch (Exception e) {
            externalDenied = true;
            Log.i(TAG, "SANDBOX_EXTERNAL_DENIED " + e.getClass().getSimpleName());
        }
        ok &= externalDenied;
        try {
            boolean ks = keystoreRoundtrip();
            Log.i(TAG, "KEYSTORE result=" + (ks ? 1 : 0));
            ok &= ks;
        } catch (Exception e) {
            Log.e(TAG, "KEYSTORE_EXCEPTION " + e, e);
            ok = false;
        }
        Log.i(TAG, "RESULT ok=" + (ok ? 1 : 0) + " state=" + nativeReadState());
    }

    private boolean keystoreRoundtrip() throws Exception {
        String stored = getSharedPreferences("lospike", MODE_PRIVATE).getString("ct", null);
        KeyStore ks = KeyStore.getInstance("AndroidKeyStore");
        ks.load(null);
        if (stored != null && ks.containsAlias(ALIAS)) {
            SecretKey key = (SecretKey) ks.getKey(ALIAS, null);
            byte[] blob = Base64.getDecoder().decode(stored);
            byte[] iv = java.util.Arrays.copyOfRange(blob, 0, 12);
            byte[] ct = java.util.Arrays.copyOfRange(blob, 12, blob.length);
            Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
            c.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, iv));
            String pt = new String(c.doFinal(ct), StandardCharsets.UTF_8);
            Log.i(TAG, "KEYSTORE_REOPEN pt=" + pt);
            return "keystore-secret-v1".equals(pt);
        }
        KeyGenerator kg = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        kg.init(new KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
        SecretKey key = kg.generateKey();
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.ENCRYPT_MODE, key);
        byte[] ct = c.doFinal("keystore-secret-v1".getBytes(StandardCharsets.UTF_8));
        byte[] iv = c.getIV();
        byte[] blob = new byte[iv.length + ct.length];
        System.arraycopy(iv, 0, blob, 0, iv.length);
        System.arraycopy(ct, 0, blob, iv.length, ct.length);
        getSharedPreferences("lospike", MODE_PRIVATE).edit().putString("ct", Base64.getEncoder().encodeToString(blob)).commit();
        return true;
    }

    @Override protected void onActivityResult(int req, int res, Intent data) {
        super.onActivityResult(req, res, data);
        if (res != RESULT_OK || data == null || data.getData() == null) {
            Log.e(TAG, "SAF_RESULT req=" + req + " res=" + res + " cancelled_or_null");
            return;
        }
        Uri uri = data.getData();
        try {
            final int flags = data.getFlags() & (Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
            try { getContentResolver().takePersistableUriPermission(uri, flags); } catch (Exception e) { Log.i(TAG, "SAF_PERSIST " + e); }
            String name = DocumentsContract.getDocumentId(uri);
            if (req == 42) {
                try (OutputStream os = getContentResolver().openOutputStream(uri)) {
                    os.write("saf-roundtrip-v1".getBytes(StandardCharsets.UTF_8));
                    os.flush();
                }
                Log.i(TAG, "SAF_WRITE_OK uri=" + uri);
            }
            StringBuilder sb = new StringBuilder();
            try (InputStream is = getContentResolver().openInputStream(uri)) {
                byte[] buf = new byte[64]; int n;
                while ((n = is.read(buf)) > 0) sb.append(new String(buf, 0, n, StandardCharsets.UTF_8));
            }
            Log.i(TAG, "SAF_READ_OK uri=" + uri + " doc=" + name + " bytes=" + sb.length() + " content=" + sb);
            getSharedPreferences("lospike", MODE_PRIVATE).edit().putString("saf_uri", uri.toString()).commit();
        } catch (Exception e) {
            Log.e(TAG, "SAF_EXCEPTION " + e, e);
        }
    }
}
