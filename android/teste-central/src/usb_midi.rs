//! REV1 pela USB host, sem o MIDI do Android (o firmware da central não tem o serviço `midi`).
//!
//! O app acha a interface USB-MIDI da controladora (classe 1 ou 0xFF, subclasse 3), pede
//! permissão, pega só essa interface (`claimInterface(..., true)`) e lê os pacotes USB-MIDI de 4
//! bytes por bulk. O som continua com o Android: no `snd-usb-audio` as interfaces de MIDI e de
//! streaming são presas com `(void *)-1`, e soltar uma delas não derruba a placa (só a interface de
//! controle de áudio derruba). Conferir na central: a card `DDJREV1` tem que continuar em
//! `/proc/asound/cards` depois que o app pega o MIDI.
//!
//! Mapeamento mínimo para o teste (números de `src/midi/rev1.rs`): play, cue, volume, EQ, pitch e
//! crossfader. O mapeamento completo fica para a versão Android de verdade.
use crate::shared::{Cmd, CmdTx};
use jni::objects::{JObject, JObjectArray, JValue};
use jni::{JNIEnv, JavaVM};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
pub struct EstadoMidi {
    pub status: Mutex<String>,
    pub ultimas: Mutex<VecDeque<String>>,
    pub total: AtomicU64,
    pub arquivo: Mutex<String>,
}

impl EstadoMidi {
    fn status(&self, s: impl Into<String>) {
        let s = s.into();
        let mut st = self.status.lock();
        if *st != s {
            log::info!("midi usb: {s}");
            *st = s;
        }
    }
}

type R<T> = jni::errors::Result<T>;

pub fn iniciar(est: Arc<EstadoMidi>, cmd: CmdTx) {
    std::thread::Builder::new()
        .name("usb-midi".into())
        .spawn(move || {
            let ctx = ndk_context::android_context();
            let vm = match unsafe { JavaVM::from_raw(ctx.vm().cast()) } {
                Ok(v) => v,
                Err(e) => return est.status(format!("sem JavaVM: {e}")),
            };
            let mut env = match vm.attach_current_thread_permanently() {
                Ok(e) => e,
                Err(e) => return est.status(format!("sem JNI: {e}")),
            };
            // Referência global da activity, que é do Android: não apagar.
            let activity = unsafe { JObject::from_raw(ctx.context().cast()) };
            let mut mapa = Mapa::default();
            // Grava cada mensagem em Android/data/com.djos.testecentral/files/rev1-midi-<hora>.txt
            // (dá para puxar com `adb pull`, sem root).
            let pasta = env.with_local_frame(16, |env| -> R<Option<String>> {
                let f = env.call_method(&activity, "getExternalFilesDir", "(Ljava/lang/String;)Ljava/io/File;", &[JValue::Object(&JObject::null())])?.l()?;
                if f.is_null() {
                    return Ok(None);
                }
                let p = env.call_method(&f, "getAbsolutePath", "()Ljava/lang/String;", &[])?.l()?;
                Ok(Some(env.get_string(&p.into())?.into()))
            });
            if let Ok(Some(pasta)) = pasta {
                let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                let caminho = format!("{pasta}/rev1-midi-{agora}.txt");
                match std::fs::File::create(&caminho) {
                    Ok(f) => {
                        log::info!("gravando o MIDI em {caminho}");
                        *est.arquivo.lock() = caminho;
                        mapa.grava = Some((std::io::BufWriter::new(f), std::time::Instant::now()));
                    }
                    Err(e) => log::warn!("não deu para gravar o MIDI em {caminho}: {e}"),
                }
            }
            let mut pediu = false;
            loop {
                let r = env.with_local_frame(64, |env| -> R<()> { ciclo(env, &activity, &est, &cmd, &mut mapa, &mut pediu) });
                if let Err(e) = r {
                    est.status(format!("erro: {e}"));
                    let _ = env.exception_clear();
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })
        .expect("thread usb-midi");
}

/// Procura a controladora; se achar e tiver permissão, lê o MIDI até ela sair.
fn ciclo(env: &mut JNIEnv, activity: &JObject, est: &EstadoMidi, cmd: &CmdTx, mapa: &mut Mapa, pediu: &mut bool) -> R<()> {
    let nome_svc = env.new_string("usb")?;
    let mgr = env.call_method(activity, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[JValue::Object(&nome_svc)])?.l()?;
    let lista = env.call_method(&mgr, "getDeviceList", "()Ljava/util/HashMap;", &[])?.l()?;
    let vals = env.call_method(&lista, "values", "()Ljava/util/Collection;", &[])?.l()?;
    let arr = JObjectArray::from(env.call_method(&vals, "toArray", "()[Ljava/lang/Object;", &[])?.l()?);
    let n = env.get_array_length(&arr)?;
    for i in 0..n {
        let dev = env.get_object_array_element(&arr, i)?;
        let ni = env.call_method(&dev, "getInterfaceCount", "()I", &[])?.i()?;
        for j in 0..ni {
            let intf = env.call_method(&dev, "getInterface", "(I)Landroid/hardware/usb/UsbInterface;", &[JValue::Int(j)])?.l()?;
            let classe = env.call_method(&intf, "getInterfaceClass", "()I", &[])?.i()?;
            let sub = env.call_method(&intf, "getInterfaceSubclass", "()I", &[])?.i()?;
            if (classe == 1 || classe == 0xFF) && sub == 3 {
                let nome = texto(env, &dev, "getProductName").unwrap_or_else(|| "controladora USB".into());
                let tem = env.call_method(&mgr, "hasPermission", "(Landroid/hardware/usb/UsbDevice;)Z", &[JValue::Object(&dev)])?.z()?;
                if !tem {
                    if !*pediu {
                        pedir_permissao(env, activity, &mgr, &dev)?;
                        *pediu = true;
                    }
                    est.status(format!("{nome}: esperando você permitir o acesso USB na tela"));
                    return Ok(());
                }
                *pediu = false;
                return ler(env, &mgr, &dev, &intf, &nome, est, cmd, mapa);
            }
        }
    }
    *pediu = false;
    est.status(format!("nenhuma controladora MIDI na USB ({n} aparelhos USB)"));
    Ok(())
}

fn texto(env: &mut JNIEnv, obj: &JObject, metodo: &str) -> Option<String> {
    let s = env.call_method(obj, metodo, "()Ljava/lang/String;", &[]).ok()?.l().ok()?;
    if s.is_null() {
        return None;
    }
    env.get_string(&s.into()).ok().map(String::from)
}

fn pedir_permissao(env: &mut JNIEnv, activity: &JObject, mgr: &JObject, dev: &JObject) -> R<()> {
    let acao = env.new_string("com.djos.testecentral.USB")?;
    let intent = env.new_object("android/content/Intent", "(Ljava/lang/String;)V", &[JValue::Object(&acao)])?;
    const FLAG_IMMUTABLE: i32 = 0x0400_0000;
    let pi = env
        .call_static_method(
            "android/app/PendingIntent",
            "getBroadcast",
            "(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;",
            &[JValue::Object(activity), JValue::Int(0), JValue::Object(&intent), JValue::Int(FLAG_IMMUTABLE)],
        )?
        .l()?;
    env.call_method(mgr, "requestPermission", "(Landroid/hardware/usb/UsbDevice;Landroid/app/PendingIntent;)V", &[JValue::Object(dev), JValue::Object(&pi)])?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn ler(env: &mut JNIEnv, mgr: &JObject, dev: &JObject, intf: &JObject, nome: &str, est: &EstadoMidi, cmd: &CmdTx, mapa: &mut Mapa) -> R<()> {
    let conn = env.call_method(mgr, "openDevice", "(Landroid/hardware/usb/UsbDevice;)Landroid/hardware/usb/UsbDeviceConnection;", &[JValue::Object(dev)])?.l()?;
    if conn.is_null() {
        est.status(format!("{nome}: o Android não abriu o aparelho"));
        return Ok(());
    }
    let ok = env.call_method(&conn, "claimInterface", "(Landroid/hardware/usb/UsbInterface;Z)Z", &[JValue::Object(intf), JValue::Bool(1)])?.z()?;
    if !ok {
        est.status(format!("{nome}: não deu para pegar a interface MIDI"));
        env.call_method(&conn, "close", "()V", &[])?;
        return Ok(());
    }
    // Endpoint de entrada (bulk ou interrupt).
    let ne = env.call_method(intf, "getEndpointCount", "()I", &[])?.i()?;
    let mut ep_in = None;
    for k in 0..ne {
        let ep = env.call_method(intf, "getEndpoint", "(I)Landroid/hardware/usb/UsbEndpoint;", &[JValue::Int(k)])?.l()?;
        let dir = env.call_method(&ep, "getDirection", "()I", &[])?.i()?;
        if dir == 0x80 {
            ep_in = Some(ep);
            break;
        }
    }
    let Some(ep_in) = ep_in else {
        est.status(format!("{nome}: interface MIDI sem entrada"));
        env.call_method(&conn, "close", "()V", &[])?;
        return Ok(());
    };
    let nome_dev = texto(env, dev, "getDeviceName").unwrap_or_default();
    est.status(format!("{nome}: lendo o MIDI pela USB (mexa nos botões)"));
    let buf = env.new_byte_array(512)?;
    let mut bytes = [0i8; 512];
    let mut vazios = 0u32;
    loop {
        let n = env.call_method(&conn, "bulkTransfer", "(Landroid/hardware/usb/UsbEndpoint;[BII)I", &[JValue::Object(&ep_in), JValue::Object(&buf), JValue::Int(512), JValue::Int(250)])?.i()?;
        if n > 0 {
            vazios = 0;
            env.get_byte_array_region(&buf, 0, &mut bytes[..n as usize])?;
            for p in bytes[..n as usize].chunks_exact(4) {
                let p = [p[0] as u8, p[1] as u8, p[2] as u8, p[3] as u8];
                let tam = match p[0] & 0x0F {
                    0x8..=0xB | 0xE => 3,
                    0xC | 0xD => 2,
                    _ => continue,
                };
                let msg = &p[1..1 + tam];
                est.total.fetch_add(1, Relaxed);
                {
                    let mut u = est.ultimas.lock();
                    u.push_front(msg.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "));
                    u.truncate(8);
                }
                mapa.trata(msg, cmd);
                mapa.gravar(msg);
            }
        } else {
            // Sem dado (tempo esgotado) ou a controladora saiu: a cada ~2 s confere se ainda está lá.
            vazios += 1;
            mapa.descarregar();
            if vazios % 8 == 0 {
                let ainda = env.with_local_frame(16, |env| -> R<bool> {
                    let lista = env.call_method(mgr, "getDeviceList", "()Ljava/util/HashMap;", &[])?.l()?;
                    let k = env.new_string(&nome_dev)?;
                    env.call_method(&lista, "containsKey", "(Ljava/lang/Object;)Z", &[JValue::Object(&k)])?.z()
                })?;
                if !ainda {
                    est.status(format!("{nome}: desconectada"));
                    env.call_method(&conn, "close", "()V", &[])?;
                    return Ok(());
                }
            }
        }
    }
}

/// Mapeamento mínimo da REV1 (canal 0-1 = decks 1-2, canal 6 = global; valores de 14 bits).
#[derive(Default)]
struct Mapa {
    grava: Option<(std::io::BufWriter<std::fs::File>, std::time::Instant)>,
    msb: [[u8; 32]; 8],
    lsb: [[u8; 32]; 8],
}

impl Mapa {
    fn gravar(&mut self, msg: &[u8]) {
        use std::io::Write;
        if let Some((w, t0)) = &mut self.grava {
            let hex: Vec<String> = msg.iter().map(|b| format!("{b:02X}")).collect();
            let _ = writeln!(w, "{:9} {}", t0.elapsed().as_millis(), hex.join(" "));
        }
    }

    fn descarregar(&mut self) {
        use std::io::Write;
        if let Some((w, _)) = &mut self.grava {
            let _ = w.flush();
        }
    }

    fn v14(&mut self, ch: usize, msb_cc: u8, is_lsb: bool, v: u8) -> f32 {
        let i = msb_cc as usize & 31;
        if is_lsb {
            self.lsb[ch][i] = v;
        } else {
            self.msb[ch][i] = v;
        }
        (((self.msb[ch][i] as u32) << 7) | self.lsb[ch][i] as u32) as f32 / 16383.0
    }

    fn trata(&mut self, msg: &[u8], cmd: &CmdTx) {
        if msg.len() < 3 {
            return;
        }
        let (st, d1, d2) = (msg[0], msg[1], msg[2]);
        let ch = (st & 0x0F) as usize;
        match st & 0xF0 {
            0x90 | 0x80 if ch < 2 => {
                let down = st & 0xF0 == 0x90 && d2 > 0;
                match d1 {
                    0x0B if down => cmd.send(Cmd::PlayToggle(ch)),
                    0x0C => cmd.send(Cmd::Cue { deck: ch, down }),
                    _ => {}
                }
            }
            0xB0 if ch < 2 => {
                let (base, is_lsb) = if d1 >= 0x20 && d1 < 0x40 { (d1 - 0x20, true) } else { (d1, false) };
                match base {
                    0x00 | 0x05 => {
                        let x = self.v14(ch, base, is_lsb, d2) as f64;
                        cmd.send(Cmd::Tempo { deck: ch, v: x });
                    }
                    0x07 | 0x0B | 0x0F => {
                        let x = self.v14(ch, base, is_lsb, d2);
                        let band = match base {
                            0x0F => 0,
                            0x0B => 1,
                            _ => 2,
                        };
                        cmd.send(Cmd::Eq { deck: ch, band, v: x });
                    }
                    0x13 => {
                        let x = self.v14(ch, base, is_lsb, d2);
                        cmd.send(Cmd::Fader { deck: ch, v: x });
                    }
                    _ => {}
                }
            }
            0xB0 if ch == 6 && (d1 == 0x1F || d1 == 0x3F) => {
                let x = self.v14(6, 0x1F, d1 == 0x3F, d2);
                cmd.send(Cmd::Crossfader(x));
            }
            _ => {}
        }
    }
}
