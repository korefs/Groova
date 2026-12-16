package cc.groova.android.poc;

import android.app.NativeActivity;
import android.app.PendingIntent;
import android.content.Intent;
import android.content.IntentSender;

import com.google.android.gms.auth.api.identity.AuthorizationRequest;
import com.google.android.gms.auth.api.identity.AuthorizationResult;
import com.google.android.gms.auth.api.identity.Identity;
import com.google.android.gms.common.api.ApiException;
import com.google.android.gms.common.api.Scope;

import java.util.Collections;

/** NativeActivity entry point and deliberately in-memory OAuth bridge. */
public final class GroovaActivity extends NativeActivity {
    private static final int REQUEST_AUTHORIZE = 8714;
    private static final String YOUTUBE_READONLY = "https://www.googleapis.com/auth/youtube.readonly";
    private static final Object LOCK = new Object();
    private static boolean pending;
    private static String result;

    /**
     * Request authorization after an explicit user action. Returns false if another
     * request is in flight or an earlier result has not yet been consumed.
     * Can be called from the native thread through JNI.
     */
    public boolean requestYoutubeAuthorization() {
        synchronized (LOCK) {
            if (pending || result != null) return false;
            pending = true;
        }
        runOnUiThread(() -> {
            if (isFinishing() || isDestroyed()) {
                finishRequest("error:activity_unavailable");
                return;
            }
            try {
                AuthorizationRequest request = AuthorizationRequest.builder()
                        .setRequestedScopes(Collections.singletonList(new Scope(YOUTUBE_READONLY)))
                        .build();
                Identity.getAuthorizationClient(this).authorize(request)
                        .addOnSuccessListener(this::handleAuthorization)
                        .addOnFailureListener(error -> finishRequest("error:authorization_failed"));
            } catch (RuntimeException error) {
                finishRequest("error:authorization_failed");
            }
        });
        return true;
    }

    private void handleAuthorization(AuthorizationResult authorization) {
        if (!authorization.hasResolution()) {
            complete(authorization);
            return;
        }
        PendingIntent intent = authorization.getPendingIntent();
        if (intent == null || isFinishing() || isDestroyed()) {
            finishRequest("error:activity_unavailable");
            return;
        }
        try {
            startIntentSenderForResult(intent.getIntentSender(), REQUEST_AUTHORIZE,
                    null, 0, 0, 0);
        } catch (IntentSender.SendIntentException | RuntimeException error) {
            finishRequest("error:resolution_failed");
        }
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != REQUEST_AUTHORIZE) return;
        if (resultCode != RESULT_OK || data == null) {
            finishRequest("error:cancelled_or_failed");
            return;
        }
        try {
            complete(Identity.getAuthorizationClient(this).getAuthorizationResultFromIntent(data));
        } catch (ApiException | RuntimeException error) {
            finishRequest("error:authorization_failed");
        }
    }

    private static void complete(AuthorizationResult authorization) {
        String token = authorization.getAccessToken();
        if (token == null || token.isEmpty()) {
            finishRequest("error:missing_token");
        } else if (authorization.getGrantedScopes() == null
                || !authorization.getGrantedScopes().contains(YOUTUBE_READONLY)) {
            finishRequest("error:scope_not_granted");
        } else {
            finishRequest("ok:" + token);
        }
    }

    private static void finishRequest(String value) {
        synchronized (LOCK) {
            if (!pending) return;
            pending = false;
            result = value;
        }
    }

    /** Returns null while waiting, otherwise consumes either ok:TOKEN or error:CODE. */
    public String takeYoutubeAuthorizationResult() {
        synchronized (LOCK) {
            String value = result;
            result = null;
            return value;
        }
    }
}
