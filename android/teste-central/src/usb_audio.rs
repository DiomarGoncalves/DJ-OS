//! Som direto para a DDJ-REV1 pela USB host, sem o Android no meio.
//!
//! O firmware da central deixou o HAL de áudio USB comentado (`/vendor/etc/audio_policy_configuration.xml`):
//! o Android não toca em placa USB nenhuma. Então o app pega a interface de saída da REV1 e manda
//! o som em URBs isócronos pelo usbfs (o `fd` do `UsbDeviceConnection`).
//!
//! Descritores da REV1 (2b73:003f, USB Audio Class 1, high speed): interface 1, alt 1 = 4 canais,
//! 24 bits (S24_3LE), 48 kHz, endpoint 0x01 isócrono **síncrono** (sem feedback), intervalo 4 =
//! um pacote por 1 ms = 48 quadros = 576 bytes. Canais 1-2 = master, 3-4 = fone. O ritmo dos URBs
//! é o relógio do motor.
use crate::app::{Audio, Stats};
use crate::engine::Engine;
use crate::shared::{Cmd, SharedSnap};
use crate::track::Track;
use jni::objects::{GlobalRef, JObject, JValue};
use jni::{JNIEnv, JavaVM};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::Instant;

const FS: u32 = 48_000;
const CANAIS: usize = 4;
const BYTES_QUADRO: usize = CANAIS * 3;
const QUADROS_PACOTE: usize = 48; // 1 ms
const PACOTES: usize = 4; // por URB: 4 ms
const URBS: usize = 4; // na fila: 16 ms

type Partes = (rtrb::Consumer<Cmd>, rtrb::Producer<Arc<Track>>);
type R<T> = jni::errors::Result<T>;

/// Tenta abrir a REV1 pela USB. Devolve as partes do motor se não der (aí o som vai para o Android).
pub fn tentar(cmds: rtrb::Consumer<Cmd>, trash: rtrb::Producer<Arc<Track>>, snap: SharedSnap, stats: Arc<Stats>) -> Result<Audio, (Partes, String)> {
    let ctx = ndk_context::android_context();
    let vm = match unsafe { JavaVM::from_raw(ctx.vm().cast()) } {
        Ok(v) => v,
        Err(e) => return Err(((cmds, trash), format!("sem JavaVM: {e}"))),
    };
    let mut env = match vm.attach_current_thread_permanently() {
        Ok(e) => e,
        Err(e) => return Err(((cmds, trash), format!("sem JNI: {e}"))),
    };
    let activity = unsafe { JObject::from_raw(ctx.context().cast()) };
    let r = env.with_local_frame(64, |env| -> R<Result<(GlobalRef, i32, u8), String>> { abrir(env, &activity) });
    let (conn, fd, ep) = match r {
        Ok(Ok(x)) => x,
        Ok(Err(motivo)) => return Err(((cmds, trash), motivo)),
        Err(e) => {
            let _ = env.exception_clear();
            return Err(((cmds, trash), format!("erro JNI: {e}")));
        }
    };
    let motor = Engine::new(FS as f64, cmds, trash, snap);
    std::thread::Builder::new()
        .name("rev1-som".into())
        .spawn(move || tocar(fd, ep, motor, stats))
        .expect("thread do som");
    let descricao = format!("DDJ-REV1 pela USB direto · 4 canais · {FS} Hz · 24 bits · fila {} ms · master 1-2, fone 3-4", PACOTES * URBS);
    log::info!("áudio: {descricao}");
    Ok(Audio { stream: None, descricao, _usb: Some(conn) })
}

/// Acha a REV1, pega a interface de saída e liga o alt de 4 canais/24 bits.
fn abrir(env: &mut JNIEnv, activity: &JObject) -> R<Result<(GlobalRef, i32, u8), String>> {
    let nome_svc = env.new_string("usb")?;
    let mgr = env.call_method(activity, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[JValue::Object(&nome_svc)])?.l()?;
    let lista = env.call_method(&mgr, "getDeviceList", "()Ljava/util/HashMap;", &[])?.l()?;
    let vals = env.call_method(&lista, "values", "()Ljava/util/Collection;", &[])?.l()?;
    let arr = jni::objects::JObjectArray::from(env.call_method(&vals, "toArray", "()[Ljava/lang/Object;", &[])?.l()?);
    let n = env.get_array_length(&arr)?;
    for i in 0..n {
        let dev = env.get_object_array_element(&arr, i)?;
        // Interface de streaming (classe 1, subclasse 2) com um endpoint de saída de 576 bytes:
        // 48 quadros × 4 canais × 3 bytes.
        let ni = env.call_method(&dev, "getInterfaceCount", "()I", &[])?.i()?;
        let mut achou = None;
        for j in 0..ni {
            let intf = env.call_method(&dev, "getInterface", "(I)Landroid/hardware/usb/UsbInterface;", &[JValue::Int(j)])?.l()?;
            let classe = env.call_method(&intf, "getInterfaceClass", "()I", &[])?.i()?;
            let sub = env.call_method(&intf, "getInterfaceSubclass", "()I", &[])?.i()?;
            let neps = env.call_method(&intf, "getEndpointCount", "()I", &[])?.i()?;
            if classe != 1 || sub != 2 || neps < 1 {
                continue;
            }
            let ep = env.call_method(&intf, "getEndpoint", "(I)Landroid/hardware/usb/UsbEndpoint;", &[JValue::Int(0)])?.l()?;
            let dir = env.call_method(&ep, "getDirection", "()I", &[])?.i()?;
            let maxp = env.call_method(&ep, "getMaxPacketSize", "()I", &[])?.i()?;
            if dir == 0 && maxp as usize == QUADROS_PACOTE * BYTES_QUADRO {
                let addr = env.call_method(&ep, "getAddress", "()I", &[])?.i()?;
                achou = Some((intf, addr as u8));
                break;
            }
        }
        let Some((intf, ep)) = achou else { continue };
        let tem = env.call_method(&mgr, "hasPermission", "(Landroid/hardware/usb/UsbDevice;)Z", &[JValue::Object(&dev)])?.z()?;
        if !tem {
            return Ok(Err("REV1 sem permissão de USB ainda (permita e abra o app de novo)".into()));
        }
        let conn = env.call_method(&mgr, "openDevice", "(Landroid/hardware/usb/UsbDevice;)Landroid/hardware/usb/UsbDeviceConnection;", &[JValue::Object(&dev)])?.l()?;
        if conn.is_null() {
            return Ok(Err("o Android não abriu a REV1".into()));
        }
        // Tira o snd-usb-audio só desta interface (a placa e o MIDI continuam) e liga o alt 4ch/24 bits.
        if !env.call_method(&conn, "claimInterface", "(Landroid/hardware/usb/UsbInterface;Z)Z", &[JValue::Object(&intf), JValue::Bool(1)])?.z()? {
            return Ok(Err("não deu para pegar a interface de som da REV1".into()));
        }
        if !env.call_method(&conn, "setInterface", "(Landroid/hardware/usb/UsbInterface;)Z", &[JValue::Object(&intf)])?.z()? {
            return Ok(Err("a REV1 recusou o modo 4 canais/24 bits".into()));
        }
        // UAC1 SET_CUR da taxa no endpoint: 48000 = 80 BB 00.
        let taxa = env.byte_array_from_slice(&[0x80, 0xBB, 0x00])?;
        let r = env
            .call_method(&conn, "controlTransfer", "(IIII[BII)I", &[JValue::Int(0x22), JValue::Int(0x01), JValue::Int(0x0100), JValue::Int(ep as i32), JValue::Object(&taxa), JValue::Int(3), JValue::Int(1000)])?
            .i()?;
        if r < 0 {
            log::warn!("REV1: SET_CUR da taxa falhou ({r}); segue assim mesmo (ela só tem 48 kHz)");
        }
        let fd = env.call_method(&conn, "getFileDescriptor", "()I", &[])?.i()?;
        return Ok(Ok((env.new_global_ref(&conn)?, fd, ep)));
    }
    Ok(Err("REV1 não está ligada na USB".into()))
}

// usbfs (linux/usbdevice_fs.h). O app é 32 bits; o kernel arm64 traduz (compat) as mesmas ioctls.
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

#[repr(C)]
struct Urb {
    c: UrbCabeca,
    iso: [PacoteIso; PACOTES],
}

const fn ioc(dir: u32, nr: u32, tam: usize) -> u32 {
    (dir << 30) | ((tam as u32) << 16) | ((b'U' as u32) << 8) | nr
}
const SUBMITURB: u32 = ioc(2, 10, std::mem::size_of::<UrbCabeca>());
const REAPURB: u32 = ioc(1, 12, std::mem::size_of::<*mut libc::c_void>());
const URB_TYPE_ISO: u8 = 0;
const URB_ISO_ASAP: u32 = 0x02;

fn tocar(fd: i32, ep: u8, mut motor: Engine, stats: Arc<Stats>) {
    // Prioridade de áudio (a mesma do THREAD_PRIORITY_URGENT_AUDIO do Android).
    let r = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, -19) };
    log::info!("rev1-som: prioridade -19 {}", if r == 0 { "ok" } else { "negada" });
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
    let dur_ns = quadros as u64 * 1_000_000_000 / FS as u64;
    // Enche e manda um URB com o próximo pedaço do motor.
    let mut encher = |u: &mut Urb, motor: &mut Engine| -> bool {
        crate::engine::sem_denormais();
        let t0 = Instant::now();
        motor.process(&mut f, CANAIS);
        let buf = unsafe { std::slice::from_raw_parts_mut(u.c.buffer as *mut u8, quadros * BYTES_QUADRO) };
        for (x, b) in f.iter().zip(buf.chunks_exact_mut(3)) {
            let v = (x.clamp(-1.0, 1.0) * 8_388_607.0) as i32;
            b[0] = v as u8;
            b[1] = (v >> 8) as u8;
            b[2] = (v >> 16) as u8;
        }
        let ns = t0.elapsed().as_nanos() as u64;
        stats.busy_ns.fetch_add(ns, Relaxed);
        stats.audio_ns.fetch_add(dur_ns, Relaxed);
        stats.max_ns.fetch_max(ns * 1000 / dur_ns, Relaxed);
        stats.quadros.store(quadros as u64, Relaxed);
        stats.blocos.fetch_add(1, Relaxed);
        u.c.status = 0;
        u.c.actual_length = 0;
        u.c.start_frame = 0;
        u.c.error_count = 0;
        for p in u.iso.iter_mut() {
            p.actual_length = 0;
            p.status = 0;
        }
        let r = unsafe { libc::ioctl(fd, SUBMITURB as _, u as *mut Urb) };
        if r < 0 {
            log::error!("rev1-som: SUBMITURB falhou: {}", std::io::Error::last_os_error());
            return false;
        }
        true
    };
    for u in urbs.iter_mut() {
        if !encher(u, &mut motor) {
            return;
        }
    }
    log::info!("rev1-som: tocando ({URBS} URBs de {PACOTES} ms)");
    loop {
        let mut p: *mut libc::c_void = std::ptr::null_mut();
        let r = unsafe { libc::ioctl(fd, REAPURB as _, &mut p as *mut *mut libc::c_void) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            log::error!("rev1-som: REAPURB falhou ({e}); som parado");
            return;
        }
        let u = unsafe { &mut *(p as *mut Urb) };
        if u.c.status != 0 || u.c.error_count > 0 {
            stats.xruns.fetch_add(1, Relaxed);
        }
        if !encher(u, &mut motor) {
            return;
        }
    }
}
