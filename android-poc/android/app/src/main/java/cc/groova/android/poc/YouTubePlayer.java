package cc.groova.android.poc;

import android.app.Activity;
import android.app.Dialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.view.View;
import android.view.WindowInsets;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Button;
import android.widget.LinearLayout;

import java.util.Collections;
import java.util.Locale;

/** A visible, user-operated embed. No JS bridge, account login or native media session. */
final class YouTubePlayer extends Dialog {
    private final LinearLayout layout;
    private final WebView web;
    private boolean loaded;

    YouTubePlayer(Activity activity, String id, String closeLabel, String retryLabel) {
        super(activity, android.R.style.Theme_Material_NoActionBar);
        layout = new LinearLayout(activity);
        layout.setOrientation(LinearLayout.VERTICAL);
        if (Build.VERSION.SDK_INT >= 35) {
            layout.setOnApplyWindowInsetsListener((view, insets) -> {
                android.graphics.Insets bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
                view.setPadding(bars.left, bars.top, bars.right, bars.bottom);
                return insets;
            });
        }
        Button close = new Button(activity);
        close.setText(closeLabel);
        close.setOnClickListener(v -> dismiss());
        layout.addView(close, LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        web = new WebView(activity);
        layout.addView(web, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1));
        Button retry = new Button(activity);
        retry.setVisibility(View.GONE);
        retry.setText(retryLabel);
        layout.addView(retry, LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        setContentView(layout);

        WebSettings settings = web.getSettings();
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setMediaPlaybackRequiresUserGesture(true);
        settings.setDomStorageEnabled(true);
        settings.setJavaScriptEnabled(true);
        web.setWebChromeClient(new WebChromeClient());
        String embed = "https://www.youtube.com/embed/" + id + "?playsinline=1&fs=0";
        String app = "https://" + activity.getPackageName().toLowerCase(Locale.ROOT);
        retry.setOnClickListener(v -> {
            retry.setVisibility(View.GONE);
            web.setVisibility(View.VISIBLE);
            web.loadUrl(embed, Collections.singletonMap("Referer", app));
        });
        web.setWebViewClient(new WebViewClient() {
            @Override public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
                // Leave YouTube's own availability messages, ads and controls alone.
                if (!request.isForMainFrame() || !embed.equals(request.getUrl().toString())) return;
                view.setVisibility(View.GONE);
                retry.setVisibility(View.VISIBLE);
            }

            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                Uri url = request.getUrl();
                if (!request.isForMainFrame() || embed.equals(url.toString())) return false;
                if (request.hasGesture() && "https".equals(url.getScheme())) {
                    try { activity.startActivity(new Intent(Intent.ACTION_VIEW, url)); }
                    catch (ActivityNotFoundException ignored) { }
                }
                return true;
            }

            @Override public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
                dismiss();
                return true;
            }
        });
        // Don't load a player into a tiny split-screen window or crop its controls.
        int minimum = (int) Math.ceil(200 * activity.getResources().getDisplayMetrics().density);
        web.addOnLayoutChangeListener((v, l, t, r, b, oldL, oldT, oldR, oldB) -> {
            if (r - l < minimum || b - t < minimum) {
                v.post(this::dismiss);
            } else if (!loaded) {
                loaded = true;
                web.loadUrl(embed, Collections.singletonMap("Referer", app));
            }
        });
    }

    @Override protected void onStop() {
        layout.removeView(web);
        web.destroy();
        super.onStop();
    }
}
