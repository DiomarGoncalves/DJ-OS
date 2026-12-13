//! Som do celular por Bluetooth num deck (ou no master), como no DJ OS do Linux.
//!
//! Na central o celular conecta no Bluetooth dela (pilha "goc" da iMotor, que só *recebe* som).
//! O `gocsdk` (root, uid 0) toca o som no Android marcado como "não pode ser capturado por app",
//! então a captura vem de um ajudante root (`apk/.../CapturaRoot.java`, por `app_process`):
//! o DJ OS escreve `celular.sh` e o serviço `messi` da iMotor (root, ver
//! `docs/desenvolvimento/central-rk3326.md`) o executa. O script liga o módulo de captura interna
//! (`r_submix`, que a central traz desligado: cópia corrigida da configuração de áudio montada
//! por cima, só na memória, reiniciar a central desfaz) e sobe o ajudante, que manda PCM 16 bits
//! 48 kHz estéreo pelo socket local `djos_celular`. Desconectando, o ajudante sai sozinho.
//!
//! Detalhe da central: o Bluetooth pausa o celular se ninguém do aparelho der o play (foco do
//! som). A activity dá o play pelo serviço de música do Bluetooth ao conectar.

/// Para onde vai o som do celular (índice salvo nas configurações).
pub const ROUTES: [&str; 4] = ["DESLIGADO", "DECK 4", "DECK 3", "MASTER (ambiente)"];

/// Destino no motor: deck (0-3) ou `None` = master.
pub fn route_target(route: usize) -> Option<usize> {
    match route {
        1 => Some(3),
        2 => Some(2),
        _ => None,
    }
}

#[cfg(target_os = "android")]
pub use android::iniciar;

#[cfg(target_os = "android")]
mod android {
    use crate::app::SharedApp;
    use crate::shared::{Cmd, CmdTx};
    use jni::objects::{JClass, JObject, JString, JValue};
    use jni::{JNIEnv, JavaVM};
    use std::io::Read;
    use std::os::android::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixStream};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// Fila celular → motor: 1 s a 48 kHz (o motor segura ~0,2 s e corrige o relógio).
    const FILA: usize = 48_000;
    const SCRIPT: &str = "/data/data/com.djos.android/files/celular.sh";
    const LOG: &str = "/data/local/tmp/djos-celular.log";
    /// Pico do som recebido no último meio segundo (f32 em bits), para o estado na tela.
    static PICO: AtomicU32 = AtomicU32::new(0);

    /// Roda como root (serviço `messi`): liga o r_submix se preciso e sobe o ajudante.
    const SCRIPT_TXT: &str = r#"#!/system/bin/sh
# DJ OS: som do celular (Bluetooth da central) para o DJ OS. Escrito pelo DJ OS (src/phone.rs),
# executado como root pelo serviço "messi". Não grava nada no sistema.
exec > /data/local/tmp/djos-celular.log 2>&1
date
if ! dumpsys media.audio_policy | grep -q "name: r_submix"; then
  A=/data/local/tmp/djos-audio
  mkdir -p $A
  for f in audio_policy_configuration.xml audio_policy_configuration_common.xml; do
    [ -f /vendor/etc/$f ] || continue
    sed 's#</modules>#<xi:include href="r_submix_audio_policy_configuration.xml"/></modules>#' /vendor/etc/$f > $A/$f
    chmod 644 $A/$f
    chcon u:object_r:vendor_configs_file:s0 $A/$f
    mount -o bind $A/$f /vendor/etc/$f
  done
  echo "r_submix ligado; reiniciando o audioserver"
  stop audioserver
  sleep 1
  start audioserver
  sleep 3
fi
APK=$(pm path com.djos.android | head -n 1 | cut -d: -f2)
echo "ajudante: $APK"
chmod 644 /data/local/tmp/djos-celular.log
CLASSPATH=$APK exec app_process /system/bin com.djos.android.CapturaRoot
"#;

    pub fn iniciar(app: SharedApp, cmd: CmdTx) {
        std::thread::Builder::new()
            .name("celular".into())
            .spawn(move || {
                let ctx = ndk_context::android_context();
                let Ok(vm) = (unsafe { JavaVM::from_raw(ctx.vm().cast()) }) else { return log::error!("celular: sem JavaVM") };
                let Ok(mut env) = vm.attach_current_thread_permanently() else { return log::error!("celular: sem JNI") };
                // O contexto que o Rust recebe é o Application (referência global do Android: não
                // apagar); o método da tela é estático.
                let app_android = unsafe { JObject::from_raw(ctx.context().cast()) };
                let tela = match classe(&mut env, &app_android, "com.djos.android.DjOsActivity") {
                    Ok(c) => c,
                    Err(e) => return log::error!("celular: sem a classe da tela: {e}: {}", excecao(&mut env)),
                };
                let tela_cls: &JClass = tela.as_obj().into();
                let estado = |app: &SharedApp, s: &str| app.lock().phone_status = s.into();

                let mut ligado: Option<(UnixStream, Arc<AtomicBool>)> = None;
                let mut chamou: Option<Instant> = None;
                loop {
                    std::thread::sleep(Duration::from_millis(300));
                    let quer = app.lock().settings.phone_in != 0;
                    if !quer {
                        if let Some((sock, viva)) = ligado.take() {
                            viva.store(false, Relaxed);
                            let _ = sock.shutdown(std::net::Shutdown::Both);
                            cmd.send(Cmd::LineInDetach);
                            log::info!("celular: desligado");
                        }
                        chamou = None;
                        estado(&app, "desligado");
                        continue;
                    }
                    if let Some((_, viva)) = &ligado {
                        if viva.load(Relaxed) {
                            let pico = f32::from_bits(PICO.swap(0, Relaxed));
                            let nivel = if pico < 1e-4 { "sem som (o celular está tocando?)".into() } else { format!("nível {:.0} dB", 20.0 * pico.log10()) };
                            estado(&app, &format!("recebendo o som do Bluetooth · {nivel}"));
                            continue;
                        }
                        // A leitura acabou (ajudante caiu): tenta de novo.
                        ligado = None;
                        cmd.send(Cmd::LineInDetach);
                        chamou = None;
                    }
                    match conectar() {
                        Ok(sock) => {
                            let Ok(leitor) = sock.try_clone() else { continue };
                            let (tx, rx) = rtrb::RingBuffer::<[f32; 2]>::new(FILA);
                            cmd.send(Cmd::LineInAttach(rx));
                            let viva = Arc::new(AtomicBool::new(true));
                            let v2 = viva.clone();
                            std::thread::Builder::new()
                                .name("celular-som".into())
                                .spawn(move || ler(leitor, tx, v2))
                                .expect("thread celular-som");
                            ligado = Some((sock, viva));
                            if env.call_static_method(tela_cls, "ligarCelular", "()V", &[]).is_err() {
                                log::warn!("celular: ligarCelular: {}", excecao(&mut env));
                            }
                            log::info!("celular: recebendo");
                            estado(&app, "recebendo o som do Bluetooth");
                        }
                        Err(_) if chamou.is_some_and(|t| t.elapsed() < Duration::from_secs(20)) => {}
                        Err(_) if chamou.is_some() => {
                            let ultima = std::fs::read_to_string(LOG).ok().and_then(|l| l.lines().last().map(str::to_owned));
                            log::warn!("celular: o ajudante não respondeu: {ultima:?}");
                            estado(&app, &format!("o ajudante root não respondeu ({})", ultima.unwrap_or_else(|| LOG.into())));
                            app.lock().settings.phone_in = 0;
                        }
                        Err(_) => {
                            chamou = Some(Instant::now());
                            match chamar_ajudante() {
                                Ok(()) => estado(&app, "ligando a captura do Bluetooth…"),
                                Err(e) => {
                                    log::warn!("celular: {e}");
                                    estado(&app, &format!("erro: {e}"));
                                }
                            }
                        }
                    }
                }
            })
            .expect("thread celular");
    }

    fn conectar() -> std::io::Result<UnixStream> {
        UnixStream::connect_addr(&SocketAddr::from_abstract_name(b"djos_celular")?)
    }

    /// Escreve o script e pede ao serviço root da iMotor (`messi`) para rodá-lo. O SELinux da
    /// central é Permissive, então o app consegue mexer nessas propriedades.
    fn chamar_ajudante() -> Result<(), String> {
        let dir = std::path::Path::new(SCRIPT).parent().unwrap();
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(SCRIPT, SCRIPT_TXT).map_err(|e| format!("{SCRIPT}: {e}"))?;
        for (k, v) in [("sys.messi.cmd", "/system/bin/sh"), ("sys.messi.param", SCRIPT), ("ctl.start", "messi")] {
            let ok = std::process::Command::new("/system/bin/setprop").args([k, v]).status().map_err(|e| e.to_string())?;
            if !ok.success() {
                return Err(format!("setprop {k} falhou"));
            }
        }
        log::info!("celular: ajudante root chamado");
        Ok(())
    }

    /// Lê o PCM do ajudante e manda para a fila do motor.
    fn ler(mut sock: UnixStream, mut tx: rtrb::Producer<[f32; 2]>, viva: Arc<AtomicBool>) {
        let mut buf = [0u8; 3840]; // 20 ms
        let mut perdidos = 0u64;
        let mut blocos = 0u64;
        while viva.load(Relaxed) {
            if let Err(e) = sock.read_exact(&mut buf) {
                log::info!("celular-som: fim da captura: {e}");
                break;
            }
            let mut pico = f32::from_bits(PICO.load(Relaxed));
            for q in buf.chunks_exact(4) {
                let l = i16::from_le_bytes([q[0], q[1]]) as f32 / 32768.0;
                let r = i16::from_le_bytes([q[2], q[3]]) as f32 / 32768.0;
                pico = pico.max(l.abs()).max(r.abs());
                if tx.push([l, r]).is_err() {
                    perdidos += 1;
                }
            }
            PICO.store(pico.to_bits(), Relaxed);
            blocos += 1;
            if blocos % 500 == 0 {
                log::info!("celular-som: {} s recebidos, pico {pico:.3}", blocos / 50);
            }
        }
        viva.store(false, Relaxed);
        if perdidos > 0 {
            log::info!("celular-som: {perdidos} quadros descartados com a fila cheia");
        }
    }

    /// Limpa a exceção Java pendente e devolve o texto dela (para o registro).
    fn excecao(env: &mut JNIEnv) -> String {
        let Ok(t) = env.exception_occurred() else { return String::new() };
        if t.is_null() {
            return String::new();
        }
        let _ = env.exception_clear();
        let Ok(s) = env.call_method(&t, "toString", "()Ljava/lang/String;", &[]).and_then(|v| v.l()) else { return "?".into() };
        env.get_string(&JString::from(s)).map(String::from).unwrap_or_default()
    }

    /// Uma classe Java do app, pelo class loader dele (o de uma thread nativa não a enxerga).
    fn classe(env: &mut JNIEnv, contexto: &JObject, nome: &str) -> jni::errors::Result<jni::objects::GlobalRef> {
        let loader = env.call_method(contexto, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
        let nome = env.new_string(nome)?;
        let cls = env.call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&nome)])?.l()?;
        env.new_global_ref(cls)
    }
}
