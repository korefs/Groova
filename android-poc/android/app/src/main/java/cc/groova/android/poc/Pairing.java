package cc.groova.android.poc;

import android.content.Context;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.AtomicFile;

import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import java.util.Arrays;

import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** Only the encrypted app-to-app key goes on disk. Never log bridge arguments. */
final class Pairing {
    private static final String ALIAS = "groova.local-transfer";
    private static final String PROVIDER = "AndroidKeyStore";

    static synchronized String command(Context context, String action, String value) {
        AtomicFile file = new AtomicFile(new File(context.getNoBackupFilesDir(), "desktop.key"));
        try {
            KeyStore store = KeyStore.getInstance(PROVIDER);
            store.load(null);
            if (action.equals("forget")) {
                store.deleteEntry(ALIAS);
                file.delete();
                return "ok";
            }
            SecretKey key = (SecretKey) store.getKey(ALIAS, null);
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            if (action.equals("get")) {
                if (key == null) return null;
                byte[] bytes = file.readFully();
                if (bytes.length != 12 + 44 + 16) return null;
                cipher.init(Cipher.DECRYPT_MODE, key, new GCMParameterSpec(128, bytes, 0, 12));
                return new String(cipher.doFinal(bytes, 12, bytes.length - 12), StandardCharsets.US_ASCII);
            }
            if (!action.equals("save") || value.length() != 44) return null;
            if (key == null) {
                KeyGenerator generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER);
                generator.init(new KeyGenParameterSpec.Builder(ALIAS,
                        KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build());
                key = generator.generateKey();
            }
            cipher.init(Cipher.ENCRYPT_MODE, key);
            byte[] encrypted = cipher.doFinal(value.getBytes(StandardCharsets.US_ASCII));
            byte[] iv = cipher.getIV();
            if (iv.length != 12) return null;
            byte[] bytes = Arrays.copyOf(iv, iv.length + encrypted.length);
            System.arraycopy(encrypted, 0, bytes, iv.length, encrypted.length);
            FileOutputStream out = file.startWrite();
            try {
                out.write(bytes);
                file.finishWrite(out);
            } catch (IOException e) {
                file.failWrite(out);
                throw e;
            }
            return Arrays.equals(file.readFully(), bytes) ? "ok" : null;
        } catch (GeneralSecurityException | IOException | RuntimeException ignored) {
            return null;
        }
    }
}
