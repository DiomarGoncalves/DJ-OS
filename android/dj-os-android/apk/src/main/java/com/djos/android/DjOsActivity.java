package com.djos.android;

import android.content.ComponentName;
import android.media.browse.MediaBrowser;
import android.media.session.MediaController;
import android.util.Log;

/**
 * A tela do DJ OS (o desenho é todo do Rust, pela NativeActivity). Aqui fica só o que precisa ser
 * Java dentro do app: dar o play no Bluetooth da central (celular no deck, src/phone.rs).
 * A captura do som em si é do ajudante root (CapturaRoot).
 */
public class DjOsActivity extends android.app.NativeActivity {
    private static final String TAG = "djos";
    private MediaBrowser navegador;
    /** A tela aberta (o Rust só recebe o Application, então chama os métodos estáticos). */
    private static volatile DjOsActivity atual;

    @Override
    protected void onCreate(android.os.Bundle salvo) {
        atual = this;
        super.onCreate(salvo);
        // Ler e apagar música no pendrive/HD (apagar: menu de segurar do browser). Pede uma vez.
        String[] p = {android.Manifest.permission.READ_EXTERNAL_STORAGE, android.Manifest.permission.WRITE_EXTERNAL_STORAGE};
        for (String x : p) {
            if (checkSelfPermission(x) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
                requestPermissions(p, 1);
                break;
            }
        }
    }

    @Override
    protected void onDestroy() {
        if (atual == this) atual = null;
        super.onDestroy();
    }

    /**
     * Chamado pelo Rust. O Bluetooth da central (pilha "goc") só toca quando alguém do aparelho dá
     * o play e pega o foco do som; com o play só no celular, ele pausa. Fazemos o que o app de
     * música da iMotor faz: play pelo serviço de música do Bluetooth.
     */
    public static void ligarCelular() {
        DjOsActivity a = atual;
        if (a != null) a.runOnUiThread(a::tocarBluetooth);
    }

    private void tocarBluetooth() {
        try {
            if (navegador != null) navegador.disconnect();
            ComponentName bt = new ComponentName("com.android.bluetooth",
                    "com.android.bluetooth.avrcpcontroller.BluetoothMediaBrowserService");
            navegador = new MediaBrowser(this, bt, new MediaBrowser.ConnectionCallback() {
                @Override public void onConnected() {
                    try {
                        new MediaController(DjOsActivity.this, navegador.getSessionToken())
                                .getTransportControls().play();
                        Log.i(TAG, "celular: play no Bluetooth");
                    } catch (Exception e) { Log.w(TAG, "celular: play falhou: " + e); }
                }
                @Override public void onConnectionFailed() { Log.w(TAG, "celular: sem o serviço de música do Bluetooth"); }
            }, null);
            navegador.connect();
        } catch (Exception e) {
            Log.w(TAG, "celular: " + e);
        }
    }
}
