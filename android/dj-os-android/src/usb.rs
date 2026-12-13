//! Controladora pela USB host, sem o Android no meio (só Android).
//!
//! O firmware da central (RK3326, Android 11 32 bits) não tem o serviço MIDI do Android e deixou o
//! HAL de áudio USB desligado. Então o DJ OS abre a controladora sozinho:
//!
//! 1. Java (JNI, uma vez por conexão): acha o aparelho no `UsbManager`, pede a permissão, abre,
//!    pega a interface MIDI (classe 1, subclasse 3) e, se tiver, a de som de 4 canais/24 bits
//!    (classe 1, subclasse 2, pacote de 576 bytes = 48 quadros × 4 canais × 3 bytes), liga o alt
//!    dela e manda `SET_CUR` de 48 kHz. Pegar essas interfaces não derruba a placa de som do
//!    kernel (o `snd-usb-audio` as prende com `(void *)-1`).
//! 2. Rust (usbfs no `fd` da conexão): MIDI por bulk (`USBDEVFS_BULK`), LEDs por bulk de volta e
//!    som por URBs isócronos (`USBDEVFS_SUBMITURB`/`REAPURB`). O app é 32 bits; o kernel arm64
//!    traduz as structs (compat).
//!
//! DDJ-REV1 (2b73:003f, USB Audio Class 1): interface 1 alt 1 = saída 4 canais S24_3LE 48 kHz,
//! endpoint 0x01 isócrono síncrono (sem feedback), 1 pacote por ms; interface 4 = MIDI, bulk 0x84
//! (entrada) e 0x03 (saída). Estudo completo: `docs/central-rk3326.md` no DJ OS do Linux.
use crate::audio_out;
use jni::objects::{GlobalRef, JObject, JObjectArray, JValue};
use jni::{JNIEnv, JavaVM};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

type R<T> = jni::errors::Result<T>;

/// Uma controladora aberta.
struct Aberta {
    nome: String,
    conn: GlobalRef,
    viva: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

/// Procura a controladora a cada segundo; abre quando aparece e limpa quando sai.
pub fn iniciar() {
    std::thread::Builder::new()
        .name("usb".into())
        .spawn(|| {
            let ctx = ndk_context::android_context();
            let Ok(vm) = (unsafe { JavaVM::from_raw(ctx.vm().cast()) }) else { return log::error!("usb: sem JavaVM") };
            let Ok(mut env) = vm.attach_current_thread_permanently() else { return log::error!("usb: sem JNI") };
            // Referência global da activity, que é do Android: não apagar.
            let activity = unsafe { JObject::from_raw(ctx.context().cast()) };
            let mut aberta: Option<Aberta> = None;
            let mut pediu = false;
            loop {
                if let Some(a) = &aberta {
                    if !a.viva.load(Relaxed) {
                        let a = aberta.take().expect("aberta");
                        fechar(&mut env, a);
                    }
                }
                if aberta.is_none() {
                    match env.with_local_frame(64, |env| abrir(env, &activity, &mut pediu)) {
                        Ok(Some(a)) => aberta = Some(a),
                        Ok(None) => {}
                        Err(e) => {
                            let _ = env.exception_clear();
                            log::warn!("usb: {e}");
                        }
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })
        .expect("thread usb");
}

fn fechar(env: &mut JNIEnv, a: Aberta) {
    log::info!("usb: {} desconectada", a.nome);
    *crate::midi::PORTA.lock() = None;
    *crate::midi::SAIDA.lock() = None;
    audio_out::USB_ATIVO.store(false, Relaxed);
    *audio_out::STATUS.lock() = audio_out::status_central();
    let _ = env.call_method(a.conn.as_obj(), "close", "()V", &[]);
    for t in a.threads {
        let _ = t.join();
    }
}

fn texto(env: &mut JNIEnv, obj: &JObject, metodo: &str) -> Option<String> {
    let s = env.call_method(obj, metodo, "()Ljava/lang/String;", &[]).ok()?.l().ok()?;
    if s.is_null() {
        return None;
    }
    env.get_string(&s.into()).ok().map(String::from)
}

fn int(env: &mut JNIEnv, obj: &JObject, metodo: &str) -> R<i32> {
    env.call_method(obj, metodo, "()I", &[])?.i()
}

/// Endpoint `k` de uma interface: (endereço, direção 0x80 = entrada, tamanho do pacote).
fn endpoint<'a>(env: &mut JNIEnv<'a>, intf: &JObject, k: i32) -> R<(JObject<'a>, u8, i32, i32)> {
    let ep = env.call_method(intf, "getEndpoint", "(I)Landroid/hardware/usb/UsbEndpoint;", &[JValue::Int(k)])?.l()?;
    let addr = int(env, &ep, "getAddress")? as u8;
    let dir = int(env, &ep, "getDirection")?;
    let maxp = int(env, &ep, "getMaxPacketSize")?;
    Ok((ep, addr, dir, maxp))
}

const QUADROS_PACOTE: usize = 48; // 1 ms a 48 kHz
const CANAIS: usize = 4;
const BYTES_QUADRO: usize = CANAIS * 3;

fn abrir(env: &mut JNIEnv, activity: &JObject, pediu: &mut bool) -> R<Option<Aberta>> {
    let nome_svc = env.new_string("usb")?;
    let mgr = env.call_method(activity, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[JValue::Object(&nome_svc)])?.l()?;
    let lista = env.call_method(&mgr, "getDeviceList", "()Ljava/util/HashMap;", &[])?.l()?;
    let vals = env.call_method(&lista, "values", "()Ljava/util/Collection;", &[])?.l()?;
    let arr = JObjectArray::from(env.call_method(&vals, "toArray", "()[Ljava/lang/Object;", &[])?.l()?);
    let n = env.get_array_length(&arr)?;
    for i in 0..n {
        let dev = env.get_object_array_element(&arr, i)?;
        let ni = env.call_method(&dev, "getInterfaceCount", "()I", &[])?.i()?;
        let mut midi = None;
        let mut som = None;
        for j in 0..ni {
            let intf = env.call_method(&dev, "getInterface", "(I)Landroid/hardware/usb/UsbInterface;", &[JValue::Int(j)])?.l()?;
            let (classe, sub, neps) = (int(env, &intf, "getInterfaceClass")?, int(env, &intf, "getInterfaceSubclass")?, int(env, &intf, "getEndpointCount")?);
            if (classe == 1 || classe == 0xFF) && sub == 3 && midi.is_none() {
                let (mut ent, mut sai) = (None, None);
                for k in 0..neps {
                    let (_, addr, dir, _) = endpoint(env, &intf, k)?;
                    if dir == 0x80 { ent = Some(addr) } else { sai = Some(addr) }
                }
                if let Some(e) = ent {
                    midi = Some((intf, e, sai));
                }
            } else if classe == 1 && sub == 2 && neps >= 1 && som.is_none() {
                let (_, addr, dir, maxp) = endpoint(env, &intf, 0)?;
                if dir == 0 && maxp as usize == QUADROS_PACOTE * BYTES_QUADRO {
                    som = Some((intf, addr));
                }
            }
        }
        let Some((intf_midi, ep_in, ep_out)) = midi else { continue };
        let nome = texto(env, &dev, "getProductName").unwrap_or_else(|| "controladora USB".into());
        let tem = env.call_method(&mgr, "hasPermission", "(Landroid/hardware/usb/UsbDevice;)Z", &[JValue::Object(&dev)])?.z()?;
        if !tem {
            if !*pediu {
                pedir_permissao(env, activity, &mgr, &dev)?;
                *pediu = true;
                log::info!("usb: pedindo permissão para {nome}");
            }
            return Ok(None);
        }
        *pediu = false;
        let conn = env.call_method(&mgr, "openDevice", "(Landroid/hardware/usb/UsbDevice;)Landroid/hardware/usb/UsbDeviceConnection;", &[JValue::Object(&dev)])?.l()?;
        if conn.is_null() {
            log::warn!("usb: o Android não abriu {nome}");
            return Ok(None);
        }
        if !env.call_method(&conn, "claimInterface", "(Landroid/hardware/usb/UsbInterface;Z)Z", &[JValue::Object(&intf_midi), JValue::Bool(1)])?.z()? {
            log::warn!("usb: {nome}: não deu para pegar a interface MIDI");
            env.call_method(&conn, "close", "()V", &[])?;
            return Ok(None);
        }
        let fd = env.call_method(&conn, "getFileDescriptor", "()I", &[])?.i()?;
        let viva = Arc::new(AtomicBool::new(true));
        let mut threads = Vec::new();

        // Som pela USB (se a controladora tiver a saída de 4 canais/24 bits).
        if let Some((intf_som, ep_som)) = som {
            let ok = env.call_method(&conn, "claimInterface", "(Landroid/hardware/usb/UsbInterface;Z)Z", &[JValue::Object(&intf_som), JValue::Bool(1)])?.z()?
                && env.call_method(&conn, "setInterface", "(Landroid/hardware/usb/UsbInterface;)Z", &[JValue::Object(&intf_som)])?.z()?;
            if ok {
                // UAC1 SET_CUR da taxa no endpoint: 48000 = 80 BB 00.
                let taxa = env.byte_array_from_slice(&[0x80, 0xBB, 0x00])?;
                let r = env
                    .call_method(&conn, "controlTransfer", "(IIII[BII)I", &[JValue::Int(0x22), JValue::Int(0x01), JValue::Int(0x0100), JValue::Int(ep_som as i32), JValue::Object(&taxa), JValue::Int(3), JValue::Int(1000)])?
                    .i()?;
                if r < 0 {
                    log::warn!("usb: SET_CUR da taxa falhou ({r}); segue assim mesmo");
                }
                let v = viva.clone();
                let nome2 = nome.clone();
                threads.push(std::thread::Builder::new().name("usb-som".into()).spawn(move || som_usb(fd, ep_som, v, nome2)).expect("thread usb-som"));
            } else {
                log::warn!("usb: {nome}: a saída de som não abriu");
            }
        }

        // MIDI: entrada por bulk; LEDs de volta pela saída.
        if let Some(ep_out) = ep_out {
            let v = viva.clone();
            *crate::midi::SAIDA.lock() = Some(Box::new(move |msg: &[u8]| v.load(Relaxed) && midi_enviar(fd, ep_out, msg)));
        }
        {
            let v = viva.clone();
            threads.push(std::thread::Builder::new().name("usb-midi".into()).spawn(move || midi_ler(fd, ep_in, v)).expect("thread usb-midi"));
        }
        *crate::midi::PORTA.lock() = Some(nome.clone());
        log::info!("usb: {nome} aberta (MIDI 0x{ep_in:02X}, LEDs {:?})", ep_out.map(|e| format!("0x{e:02X}")));
        return Ok(Some(Aberta { nome, conn: env.new_global_ref(&conn)?, viva, threads }));
    }
    Ok(None)
}

fn pedir_permissao(env: &mut JNIEnv, activity: &JObject, mgr: &JObject, dev: &JObject) -> R<()> {
    let acao = env.new_string("com.djos.android.USB")?;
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

// ---- usbfs (linux/usbdevice_fs.h) ----

const fn ioc(dir: u32, nr: u32, tam: usize) -> u32 {
    (dir << 30) | ((tam as u32) << 16) | ((b'U' as u32) << 8) | nr
}

#[repr(C)]
struct Bulk {
    ep: u32,
    len: u32,
    timeout: u32,
    data: *mut libc::c_void,
}
const BULK: u32 = ioc(3, 2, std::mem::size_of::<Bulk>());

fn bulk(fd: i32, ep: u8, buf: &mut [u8], timeout_ms: u32) -> std::io::Result<usize> {
    let mut b = Bulk { ep: ep as u32, len: buf.len() as u32, timeout: timeout_ms, data: buf.as_mut_ptr().cast() };
    let r = unsafe { libc::ioctl(fd, BULK as _, &mut b as *mut Bulk) };
    if r < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(r as usize)
    }
}

/// Lê os pacotes USB-MIDI (4 bytes: cabo/código + até 3 bytes de MIDI) e entrega ao mapeamento.
fn midi_ler(fd: i32, ep: u8, viva: Arc<AtomicBool>) {
    let mut buf = [0u8; 512];
    while viva.load(Relaxed) {
        match bulk(fd, ep, &mut buf, 200) {
            Ok(n) => {
                for p in buf[..n].chunks_exact(4) {
                    let tam = match p[0] & 0x0F {
                        0x8..=0xB | 0xE => 3,
                        0xC | 0xD => 2,
                        _ => continue,
                    };
                    let msg = &p[1..1 + tam];
                    if crate::midi::log_left() > 0 && msg.len() >= 3 {
                        eprintln!("[midi] {:02X} {:02X} {:02X}", msg[0], msg[1], msg[2]);
                    }
                    crate::midi::entrada(msg);
                }
            }
            Err(e) if e.raw_os_error() == Some(libc::ETIMEDOUT) || e.raw_os_error() == Some(libc::EINTR) => {}
            Err(e) => {
                log::warn!("usb-midi: {e}; controladora saiu");
                viva.store(false, Relaxed);
            }
        }
    }
}

/// Uma mensagem MIDI de volta para a controladora (LEDs), no formato USB-MIDI do cabo 0.
fn midi_enviar(fd: i32, ep: u8, msg: &[u8]) -> bool {
    let Some(&st) = msg.first() else { return false };
    let mut p = [st >> 4, st, msg.get(1).copied().unwrap_or(0), msg.get(2).copied().unwrap_or(0)];
    bulk(fd, ep, &mut p, 50).is_ok()
}

#[repr(C)]
struct UrbCabeca {
    tipo: u8,
    endpoint: u8,
    status: i32,
    flags: u32,
    buffer: *mut libc::c_void,
    buffer_length: i32,
    actual_length: i32,
    start_frame: i32,
    number_of_packets: i32,
    error_count: i32,
    signr: u32,
    usercontext: *mut libc::c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PacoteIso {
    length: u32,
    actual_length: u32,
    status: u32,
}

/// Pacotes por URB (4 ms) e URBs na fila (16 ms de som pronto).
const PACOTES: usize = 4;
const URBS: usize = 4;

#[repr(C)]
struct Urb {
    c: UrbCabeca,
    iso: [PacoteIso; PACOTES],
}

const SUBMITURB: u32 = ioc(2, 10, std::mem::size_of::<UrbCabeca>());
const REAPURB: u32 = ioc(1, 12, std::mem::size_of::<*mut libc::c_void>());
const URB_TYPE_ISO: u8 = 0;
const URB_ISO_ASAP: u32 = 0x02;

/// Som pela USB: cada URB leva 4 ms do motor (4 canais, 24 bits); o ritmo em que a controladora
/// devolve os URBs é o relógio.
fn som_usb(fd: i32, ep: u8, viva: Arc<AtomicBool>, nome: String) {
    // Prioridade de áudio (a mesma do THREAD_PRIORITY_URGENT_AUDIO do Android).
    let r = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, -19) };
    if r != 0 {
        log::warn!("usb-som: prioridade de áudio negada");
    }
    let quadros = QUADROS_PACOTE * PACOTES;
    let mut f = vec![0.0f32; quadros * CANAIS];
    let mut bufs: Vec<Vec<u8>> = (0..URBS).map(|_| vec![0u8; quadros * BYTES_QUADRO]).collect();
    let mut urbs: Vec<Box<Urb>> = bufs
        .iter_mut()
        .map(|b| {
            Box::new(Urb {
                c: UrbCabeca {
                    tipo: URB_TYPE_ISO,
                    endpoint: ep,
                    status: 0,
                    flags: URB_ISO_ASAP,
                    buffer: b.as_mut_ptr().cast(),
                    buffer_length: b.len() as i32,
                    actual_length: 0,
                    start_frame: 0,
                    number_of_packets: PACOTES as i32,
                    error_count: 0,
                    signr: 0,
                    usercontext: std::ptr::null_mut(),
                },
                iso: [PacoteIso { length: (QUADROS_PACOTE * BYTES_QUADRO) as u32, ..Default::default() }; PACOTES],
            })
        })
        .collect();
    let mut encher = |u: &mut Urb| -> bool {
        audio_out::processar(&mut f, CANAIS);
        let buf = unsafe { std::slice::from_raw_parts_mut(u.c.buffer as *mut u8, quadros * BYTES_QUADRO) };
        for (x, b) in f.iter().zip(buf.chunks_exact_mut(3)) {
            let v = (x.clamp(-1.0, 1.0) * 8_388_607.0) as i32;
            b[0] = v as u8;
            b[1] = (v >> 8) as u8;
            b[2] = (v >> 16) as u8;
        }
        u.c.status = 0;
        u.c.actual_length = 0;
        u.c.start_frame = 0;
        u.c.error_count = 0;
        for p in u.iso.iter_mut() {
            p.actual_length = 0;
            p.status = 0;
        }
        unsafe { libc::ioctl(fd, SUBMITURB as _, u as *mut Urb) >= 0 }
    };
    // A saída da central para de rodar o motor antes do primeiro bloco daqui.
    audio_out::USB_ATIVO.store(true, Relaxed);
    *audio_out::STATUS.lock() = format!("{nome} · 4 canais · master 1-2, fone 3-4");
    for u in urbs.iter_mut() {
        if !encher(u) {
            log::error!("usb-som: SUBMITURB falhou: {}", std::io::Error::last_os_error());
            viva.store(false, Relaxed);
            return;
        }
    }
    log::info!("usb-som: tocando pela {nome} ({URBS} URBs de {PACOTES} ms)");
    while viva.load(Relaxed) {
        let mut p: *mut libc::c_void = std::ptr::null_mut();
        let r = unsafe { libc::ioctl(fd, REAPURB as _, &mut p as *mut *mut libc::c_void) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            log::warn!("usb-som: {e}; som da controladora parado");
            break;
        }
        let u = unsafe { &mut *(p as *mut Urb) };
        if u.c.status != 0 || u.c.error_count > 0 {
            audio_out::FALHAS.fetch_add(1, Relaxed);
        }
        if !encher(u) {
            log::warn!("usb-som: SUBMITURB falhou: {}", std::io::Error::last_os_error());
            break;
        }
    }
    audio_out::USB_ATIVO.store(false, Relaxed);
    viva.store(false, Relaxed);
}
