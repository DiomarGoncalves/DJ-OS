package com.djos.android;

import android.media.AudioFormat;
import android.media.AudioManager;
import android.media.AudioRecord;
import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.os.Looper;
import java.io.OutputStream;

/**
 * Ajudante root do "celular no deck" (src/phone.rs). Roda fora do app, como root, por
 * `app_process` (o script `celular.sh` que o DJ OS escreve e o serviço `messi` da iMotor executa).
 *
 * Por que root: o Bluetooth da central (`gocsdk`, uid 0) toca com a marca "não pode ser capturado
 * por app" (AUDIO_FLAG_NO_MEDIA_PROJECTION), então a captura normal do Android não pega. Como
 * root dá para registrar uma regra de áudio do sistema: tudo que o uid 0 tocar vai só para a
 * captura (sai dos alto-falantes da central) e daqui para o DJ OS, pelo socket local
 * "djos_celular": PCM 16 bits, 48 kHz, estéreo, sem cabeçalho.
 *
 * Termina sozinho quando o DJ OS desconecta (ou não conecta em 30 s); morrendo o processo, o
 * Android desfaz a regra e o som volta para os alto-falantes.
 *
 * As classes de audiopolicy são do sistema (fora do SDK público): tudo por reflexão.
 */
public final class CapturaRoot {
    static final String SOCKET = "djos_celular";
    static final int TAXA = 48000;

    public static void main(String[] args) throws Exception {
        Looper.prepareMainLooper();
        LocalServerSocket servidor;
        try {
            servidor = new LocalServerSocket(SOCKET);
        } catch (Exception e) {
            System.out.println("já existe um ajudante rodando: " + e);
            return;
        }
        Thread vigia = new Thread(() -> {
            try { Thread.sleep(30000); } catch (InterruptedException e) { return; }
            System.out.println("o DJ OS não conectou em 30 s: saindo");
            System.exit(0);
        });
        vigia.setDaemon(true);
        vigia.start();

        AudioRecord gravador = capturarUid0();
        System.out.println("captura pronta; esperando o DJ OS");
        LocalSocket cliente = servidor.accept();
        vigia.interrupt();
        System.out.println("DJ OS conectado");
        OutputStream saida = cliente.getOutputStream();
        byte[] buf = new byte[TAXA / 50 * 4]; // 20 ms
        gravador.startRecording();
        try {
            while (true) {
                int n = gravador.read(buf, 0, buf.length);
                if (n < 0) throw new IllegalStateException("AudioRecord.read = " + n);
                if (n > 0) saida.write(buf, 0, n);
            }
        } catch (Exception e) {
            System.out.println("fim: " + e);
        }
        gravador.stop();
        gravador.release();
        System.exit(0);
    }

    /** Regra "tudo que o uid 0 tocar vai para a captura" e o gravador dela. */
    static AudioRecord capturarUid0() throws Exception {
        Class<?> cRegra = Class.forName("android.media.audiopolicy.AudioMixingRule");
        Class<?> cRegraB = Class.forName("android.media.audiopolicy.AudioMixingRule$Builder");
        Object rb = cRegraB.getConstructor().newInstance();
        int porUid = cRegra.getField("RULE_MATCH_UID").getInt(null);
        cRegraB.getMethod("addMixRule", int.class, Object.class).invoke(rb, porUid, Integer.valueOf(0));
        Object regra = cRegraB.getMethod("build").invoke(rb);

        AudioFormat formato = new AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .setSampleRate(TAXA)
                .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                .build();
        Class<?> cMix = Class.forName("android.media.audiopolicy.AudioMix");
        Class<?> cMixB = Class.forName("android.media.audiopolicy.AudioMix$Builder");
        Object mb = cMixB.getConstructor(cRegra).newInstance(regra);
        cMixB.getMethod("setFormat", AudioFormat.class).invoke(mb, formato);
        // Só captura (sem tocar também na central): o som do celular sai só pelo DJ OS.
        cMixB.getMethod("setRouteFlags", int.class).invoke(mb, cMix.getField("ROUTE_FLAG_LOOP_BACK").getInt(null));
        Object mix = cMixB.getMethod("build").invoke(mb);

        Class<?> cPol = Class.forName("android.media.audiopolicy.AudioPolicy");
        Class<?> cPolB = Class.forName("android.media.audiopolicy.AudioPolicy$Builder");
        Object pb = cPolB.getConstructor(android.content.Context.class).newInstance((Object) null);
        cPolB.getMethod("addMix", cMix).invoke(pb, mix);
        Object politica = cPolB.getMethod("build").invoke(pb);
        int r;
        try {
            r = (Integer) AudioManager.class.getMethod("registerAudioPolicyStatic", cPol).invoke(null, politica);
        } catch (NoSuchMethodException e) {
            // Android 11: só o método da instância (que não usa o Context para isso).
            java.lang.reflect.Constructor<AudioManager> c = AudioManager.class.getDeclaredConstructor();
            c.setAccessible(true);
            r = (Integer) AudioManager.class.getMethod("registerAudioPolicy", cPol).invoke(c.newInstance(), politica);
        }
        if (r != 0) throw new IllegalStateException("registerAudioPolicy = " + r);
        System.out.println("regra de áudio registrada (uid 0 -> captura)");
        AudioRecord g = (AudioRecord) cPol.getMethod("createAudioRecordSink", cMix).invoke(politica, mix);
        if (g == null) throw new IllegalStateException("sem gravador da captura");
        return g;
    }
}
