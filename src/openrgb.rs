//! Minimal pure-Rust OpenRGB SDK Server (Protocol v3) listening on 127.0.0.1:6742.
//! Exposes the G16 RGB keyboard as a single 144-LED matrix keyboard ("G-Box Keyboard")
//! so Artemis 2, Project Aurora, SignalRGB Bridge and other OpenRGB clients can drive it
//! directly over local TCP with zero extra drivers and zero anti-cheat risk.

use crate::lighting::LightCmd;
use eframe::egui;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

pub const DEFAULT_ADDR: &str = "127.0.0.1:6742";
pub const LED_COUNT: usize = 144;
pub const MATRIX_H: u32 = 6;
pub const MATRIX_W: u32 = 24;
const HEADER_LEN: usize = 16;
const MAGIC: &[u8; 4] = b"ORGB";
const MAX_PROTO_VER: u32 = 3;

// OpenRGB NetPacket IDs
const PKT_REQUEST_CONTROLLER_COUNT: u32 = 0;
const PKT_REQUEST_CONTROLLER_DATA: u32 = 1;
const PKT_REQUEST_PROTOCOL_VERSION: u32 = 40;
const PKT_SET_CLIENT_NAME: u32 = 50;
const PKT_DEVICE_LIST_UPDATED: u32 = 100;
const PKT_REQUEST_PROFILE_LIST: u32 = 150;
const PKT_REQUEST_PLUGIN_LIST: u32 = 200;
const PKT_PLUGIN_SPECIFIC: u32 = 201;
const PKT_UPDATE_LEDS: u32 = 1050;
const PKT_UPDATE_ZONE_LEDS: u32 = 1051;
const PKT_UPDATE_SINGLE_LED: u32 = 1052;
const PKT_SET_CUSTOM_MODE: u32 = 1100;
const PKT_UPDATE_MODE: u32 = 1101;

#[derive(Clone, Debug)]
pub enum OpenRgbEvent {
    Listening(u16),
    Connected(String),
    Disconnected,
    Stopped,
    Error(String),
}

pub struct OpenRgbServerHandle {
    stop: Arc<AtomicBool>,
}

impl OpenRgbServerHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for OpenRgbServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn push_str(buf: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = (bytes.len() + 1) as u16;
    buf.extend_from_slice(&len.to_le_bytes());
    buf.extend_from_slice(bytes);
    buf.push(0);
}

/// Serialize OpenRGB `RGBController::GetDeviceDescription(ver)` payload.
pub fn build_controller_data(ver: u32, colors: &[[u8; 3]; LED_COUNT]) -> Vec<u8> {
    let mut b = Vec::with_capacity(4096);
    // Reserve 4 bytes for data_size (filled at the end, includes itself).
    b.extend_from_slice(&0u32.to_le_bytes());

    // type = DEVICE_TYPE_KEYBOARD (5)
    b.extend_from_slice(&5i32.to_le_bytes());
    push_str(&mut b, "G-Box Keyboard");
    if ver >= 1 {
        push_str(&mut b, "Dell");
    }
    push_str(&mut b, "Dell G16 RGB");
    push_str(&mut b, env!("CARGO_PKG_VERSION"));
    push_str(&mut b, "G16-7630");
    push_str(&mut b, "HID");

    // Modes: 1 mode ("Direct")
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&0i32.to_le_bytes()); // active_mode = 0
    push_str(&mut b, "Direct");
    b.extend_from_slice(&0i32.to_le_bytes()); // mode_value
    b.extend_from_slice(&0x20u32.to_le_bytes()); // MODE_FLAG_HAS_PER_LED_COLOR
    b.extend_from_slice(&0u32.to_le_bytes()); // speed_min
    b.extend_from_slice(&0u32.to_le_bytes()); // speed_max
    if ver >= 3 {
        b.extend_from_slice(&0u32.to_le_bytes()); // brightness_min
        b.extend_from_slice(&0u32.to_le_bytes()); // brightness_max
    }
    b.extend_from_slice(&0u32.to_le_bytes()); // colors_min
    b.extend_from_slice(&0u32.to_le_bytes()); // colors_max
    b.extend_from_slice(&0u32.to_le_bytes()); // speed
    if ver >= 3 {
        b.extend_from_slice(&0u32.to_le_bytes()); // brightness
    }
    b.extend_from_slice(&0u32.to_le_bytes()); // direction
    b.extend_from_slice(&1u32.to_le_bytes()); // MODE_COLORS_PER_LED
    b.extend_from_slice(&0u16.to_le_bytes()); // num_colors

    // Zones: 1 matrix zone (6x24 = 144 LEDs)
    b.extend_from_slice(&1u16.to_le_bytes());
    push_str(&mut b, "Keyboard");
    b.extend_from_slice(&2i32.to_le_bytes()); // ZONE_TYPE_MATRIX
    b.extend_from_slice(&(LED_COUNT as u32).to_le_bytes()); // leds_min
    b.extend_from_slice(&(LED_COUNT as u32).to_le_bytes()); // leds_max
    b.extend_from_slice(&(LED_COUNT as u32).to_le_bytes()); // leds_count
    let matrix_bytes = 8 + (MATRIX_H * MATRIX_W) as usize * 4;
    b.extend_from_slice(&(matrix_bytes as u16).to_le_bytes());
    b.extend_from_slice(&MATRIX_H.to_le_bytes());
    b.extend_from_slice(&MATRIX_W.to_le_bytes());
    for i in 0..LED_COUNT {
        b.extend_from_slice(&(i as u32).to_le_bytes());
    }

    // LEDs
    b.extend_from_slice(&(LED_COUNT as u16).to_le_bytes());
    for i in 0..LED_COUNT {
        push_str(&mut b, &format!("Key {i}"));
        b.extend_from_slice(&(i as u32).to_le_bytes());
    }

    // Colors
    b.extend_from_slice(&(LED_COUNT as u16).to_le_bytes());
    for &[r, g, b_ch] in colors {
        b.extend_from_slice(&[r, g, b_ch, 0]);
    }

    let total_len = b.len() as u32;
    b[0..4].copy_from_slice(&total_len.to_le_bytes());
    b
}

fn write_packet(stream: &mut TcpStream, dev_id: u32, pkt_id: u32, payload: &[u8]) -> std::io::Result<()> {
    let mut hdr = [0u8; HEADER_LEN];
    hdr[0..4].copy_from_slice(MAGIC);
    hdr[4..8].copy_from_slice(&dev_id.to_le_bytes());
    hdr[8..12].copy_from_slice(&pkt_id.to_le_bytes());
    hdr[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    stream.write_all(&hdr)?;
    if !payload.is_empty() {
        stream.write_all(payload)?;
    }
    Ok(())
}

fn read_exact_or_eof(stream: &mut TcpStream, buf: &mut [u8], stop: &AtomicBool) -> std::io::Result<bool> {
    let mut filled = 0;
    while filled < buf.len() {
        if stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        match stream.read(&mut buf[filled..]) {
            Ok(0) => return Ok(false),
            Ok(n) => filled += n,
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

fn handle_client(
    mut stream: TcpStream,
    stop: &AtomicBool,
    light_tx: &mpsc::Sender<LightCmd>,
    evt_tx: &mpsc::Sender<OpenRgbEvent>,
    ctx: &egui::Context,
) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));

    let mut proto_ver: u32 = MAX_PROTO_VER;
    let mut colors: [[u8; 3]; LED_COUNT] = [[0, 0, 0]; LED_COUNT];
    let mut hdr = [0u8; HEADER_LEN];
    let mut client_name = "OpenRGB 客户端".to_owned();

    let _ = evt_tx.send(OpenRgbEvent::Connected(client_name.clone()));
    ctx.request_repaint();

    while matches!(read_exact_or_eof(&mut stream, &mut hdr, stop), Ok(true)) {
        if &hdr[0..4] != MAGIC {
            break;
        }
        let dev_id = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let pkt_id = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
        let pkt_size = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
        if pkt_size > 1024 * 1024 {
            break;
        }
        let mut payload = vec![0u8; pkt_size];
        if pkt_size > 0 && !matches!(read_exact_or_eof(&mut stream, &mut payload, stop), Ok(true)) {
            break;
        }

        let mut dirty = false;
        match pkt_id {
            PKT_REQUEST_CONTROLLER_COUNT => {
                let _ = write_packet(&mut stream, 0, pkt_id, &1u32.to_le_bytes());
            }
            PKT_REQUEST_CONTROLLER_DATA => {
                let ver = if payload.len() >= 4 {
                    u32::from_le_bytes(payload[0..4].try_into().unwrap()).min(MAX_PROTO_VER)
                } else {
                    proto_ver
                };
                let data = build_controller_data(ver, &colors);
                let _ = write_packet(&mut stream, dev_id, pkt_id, &data);
            }
            PKT_REQUEST_PROFILE_LIST | PKT_REQUEST_PLUGIN_LIST => {
                // Empty list: data_size (u32 = 6) + count (u16 = 0)
                let _ = write_packet(&mut stream, 0, pkt_id, &[6, 0, 0, 0, 0, 0]);
            }
            PKT_PLUGIN_SPECIFIC => {
                let _ = write_packet(&mut stream, dev_id, pkt_id, &[]);
            }
            PKT_REQUEST_PROTOCOL_VERSION => {
                if payload.len() >= 4 {
                    let client_ver = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                    proto_ver = client_ver.min(MAX_PROTO_VER);
                }
                let _ = write_packet(&mut stream, 0, pkt_id, &proto_ver.to_le_bytes());
            }
            PKT_SET_CLIENT_NAME => {
                let trimmed = payload
                    .iter()
                    .copied()
                    .take_while(|&c| c != 0)
                    .collect::<Vec<u8>>();
                if let Ok(name) = String::from_utf8(trimmed) {
                    let clean = name.trim();
                    if !clean.is_empty() {
                        client_name = clean.chars().take(18).collect();
                        let _ = evt_tx.send(OpenRgbEvent::Connected(client_name.clone()));
                        ctx.request_repaint();
                    }
                }
            }
            PKT_UPDATE_LEDS => {
                if payload.len() >= 6 {
                    let n = u16::from_le_bytes(payload[4..6].try_into().unwrap()) as usize;
                    let max_n = n.min(LED_COUNT).min((payload.len() - 6) / 4);
                    for (i, slot) in colors.iter_mut().take(max_n).enumerate() {
                        let o = 6 + i * 4;
                        *slot = [payload[o], payload[o + 1], payload[o + 2]];
                    }
                    dirty = true;
                }
            }
            PKT_UPDATE_ZONE_LEDS => {
                if payload.len() >= 10 {
                    let n = u16::from_le_bytes(payload[8..10].try_into().unwrap()) as usize;
                    let max_n = n.min(LED_COUNT).min((payload.len() - 10) / 4);
                    for (i, slot) in colors.iter_mut().take(max_n).enumerate() {
                        let o = 10 + i * 4;
                        *slot = [payload[o], payload[o + 1], payload[o + 2]];
                    }
                    dirty = true;
                }
            }
            PKT_UPDATE_SINGLE_LED => {
                if payload.len() >= 8 {
                    let idx = i32::from_le_bytes(payload[0..4].try_into().unwrap());
                    if (0..LED_COUNT as i32).contains(&idx) {
                        colors[idx as usize] = [payload[4], payload[5], payload[6]];
                        dirty = true;
                    }
                }
            }
            PKT_DEVICE_LIST_UPDATED | PKT_SET_CUSTOM_MODE | PKT_UPDATE_MODE => {}
            _ => {}
        }

        if dirty {
            // Do not drop trailing frames here; the lighting worker coalesces queued frames.
            let _ = light_tx.send(LightCmd::DirectFrame(colors.to_vec()));
        }
    }

    let _ = evt_tx.send(OpenRgbEvent::Disconnected);
    ctx.request_repaint();
}

pub fn spawn_openrgb_server(
    ctx: egui::Context,
    light_tx: mpsc::Sender<LightCmd>,
    evt_tx: mpsc::Sender<OpenRgbEvent>,
) -> OpenRgbServerHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();

    std::thread::spawn(move || {
        let listener = match TcpListener::bind(DEFAULT_ADDR) {
            Ok(l) => l,
            Err(e) => {
                let _ = evt_tx.send(OpenRgbEvent::Error(format!("端口 6742 占用: {e}")));
                ctx.request_repaint();
                return;
            }
        };
        let _ = listener.set_nonblocking(true);
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(6742);
        let _ = evt_tx.send(OpenRgbEvent::Listening(port));
        ctx.request_repaint();

        while !stop_flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    handle_client(stream, &stop_flag, &light_tx, &evt_tx, &ctx);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(80));
                }
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(120));
                }
            }
        }

        let _ = evt_tx.send(OpenRgbEvent::Stopped);
        ctx.request_repaint();
    });

    OpenRgbServerHandle { stop }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_cstr(buf: &[u8], off: &mut usize) -> String {
        let len = u16::from_le_bytes(buf[*off..*off + 2].try_into().unwrap()) as usize;
        *off += 2;
        assert!(len >= 1);
        let s = std::str::from_utf8(&buf[*off..*off + len - 1])
            .unwrap()
            .to_owned();
        assert_eq!(buf[*off + len - 1], 0);
        *off += len;
        s
    }

    fn verify_controller_data(ver: u32) {
        let mut colors = [[0u8; 3]; LED_COUNT];
        for (i, c) in colors.iter_mut().enumerate() {
            *c = [(i % 255) as u8, ((i * 3) % 255) as u8, ((i * 7) % 255) as u8];
        }
        let buf = build_controller_data(ver, &colors);
        let declared = u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize;
        assert_eq!(declared, buf.len());

        let mut off = 4;
        let dev_type = i32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
        off += 4;
        assert_eq!(dev_type, 5);
        assert_eq!(read_cstr(&buf, &mut off), "G-Box Keyboard");
        if ver >= 1 {
            assert_eq!(read_cstr(&buf, &mut off), "Dell");
        }
        assert_eq!(read_cstr(&buf, &mut off), "Dell G16 RGB");
        assert_eq!(read_cstr(&buf, &mut off), env!("CARGO_PKG_VERSION"));
        assert_eq!(read_cstr(&buf, &mut off), "G16-7630");
        assert_eq!(read_cstr(&buf, &mut off), "HID");

        let num_modes = u16::from_le_bytes(buf[off..off + 2].try_into().unwrap());
        off += 2;
        assert_eq!(num_modes, 1);
        let active_mode = i32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
        off += 4;
        assert_eq!(active_mode, 0);
        assert_eq!(read_cstr(&buf, &mut off), "Direct");
        off += 4; // mode_value
        let mode_flags = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
        off += 4;
        assert_eq!(mode_flags, 0x20);
        off += 8; // speed_min, speed_max
        if ver >= 3 {
            off += 8; // brightness_min, brightness_max
        }
        off += 8; // colors_min, colors_max
        off += 4; // speed
        if ver >= 3 {
            off += 4; // brightness
        }
        off += 4; // direction
        let color_mode = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
        off += 4;
        assert_eq!(color_mode, 1);
        let mode_colors = u16::from_le_bytes(buf[off..off + 2].try_into().unwrap());
        off += 2;
        assert_eq!(mode_colors, 0);

        let num_zones = u16::from_le_bytes(buf[off..off + 2].try_into().unwrap());
        off += 2;
        assert_eq!(num_zones, 1);
        assert_eq!(read_cstr(&buf, &mut off), "Keyboard");
        let zone_type = i32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
        off += 4;
        assert_eq!(zone_type, 2);
        let leds_min = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
        let leds_max = u32::from_le_bytes(buf[off + 4..off + 8].try_into().unwrap());
        let leds_cnt = u32::from_le_bytes(buf[off + 8..off + 12].try_into().unwrap());
        off += 12;
        assert_eq!((leds_min, leds_max, leds_cnt), (144, 144, 144));
        let matrix_len = u16::from_le_bytes(buf[off..off + 2].try_into().unwrap()) as usize;
        off += 2;
        assert_eq!(matrix_len, 8 + LED_COUNT * 4);
        let mh = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
        let mw = u32::from_le_bytes(buf[off + 4..off + 8].try_into().unwrap());
        assert_eq!((mh, mw), (MATRIX_H, MATRIX_W));
        off += matrix_len;

        let num_leds = u16::from_le_bytes(buf[off..off + 2].try_into().unwrap()) as usize;
        off += 2;
        assert_eq!(num_leds, LED_COUNT);
        for i in 0..LED_COUNT {
            assert_eq!(read_cstr(&buf, &mut off), format!("Key {i}"));
            let val = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
            off += 4;
            assert_eq!(val, i);
        }

        let num_colors = u16::from_le_bytes(buf[off..off + 2].try_into().unwrap()) as usize;
        off += 2;
        assert_eq!(num_colors, LED_COUNT);
        for c in &colors {
            assert_eq!(&buf[off..off + 3], c);
            assert_eq!(buf[off + 3], 0);
            off += 4;
        }
        assert_eq!(off, buf.len());
    }

    #[test]
    fn controller_data_layout_v0_v1_v3() {
        verify_controller_data(0);
        verify_controller_data(1);
        verify_controller_data(3);
    }

    fn read_packet(stream: &mut TcpStream) -> (u32, u32, Vec<u8>) {
        let mut hdr = [0u8; HEADER_LEN];
        stream.read_exact(&mut hdr).unwrap();
        assert_eq!(&hdr[0..4], MAGIC);
        let dev_id = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let pkt_id = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
        let size = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as usize;
        let mut payload = vec![0u8; size];
        if size > 0 {
            stream.read_exact(&mut payload).unwrap();
        }
        (dev_id, pkt_id, payload)
    }

    #[test]
    fn tcp_loopback_protocol_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        let (light_tx, light_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let ctx = egui::Context::default();

        let srv = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            handle_client(stream, &stop_srv, &light_tx, &evt_tx, &ctx);
        });

        let mut client = TcpStream::connect(addr).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(2))).unwrap();

        // 1. Protocol version negotiation (5 -> capped at 3)
        write_packet(&mut client, 0, PKT_REQUEST_PROTOCOL_VERSION, &5u32.to_le_bytes()).unwrap();
        let (_, pid, payload) = read_packet(&mut client);
        assert_eq!(pid, PKT_REQUEST_PROTOCOL_VERSION);
        assert_eq!(u32::from_le_bytes(payload.try_into().unwrap()), 3);

        // 2. Controller count == 1
        write_packet(&mut client, 0, PKT_REQUEST_CONTROLLER_COUNT, &[]).unwrap();
        let (_, pid, payload) = read_packet(&mut client);
        assert_eq!(pid, PKT_REQUEST_CONTROLLER_COUNT);
        assert_eq!(u32::from_le_bytes(payload.try_into().unwrap()), 1);

        // 3. Controller data valid length
        write_packet(&mut client, 0, PKT_REQUEST_CONTROLLER_DATA, &[]).unwrap();
        let (dev_id, pid, payload) = read_packet(&mut client);
        assert_eq!((dev_id, pid), (0, PKT_REQUEST_CONTROLLER_DATA));
        let declared = u32::from_le_bytes(payload[0..4].try_into().unwrap()) as usize;
        assert_eq!(declared, payload.len());

        // 3b. Empty profile & plugin lists (required by openrgb-python)
        write_packet(&mut client, 0, PKT_REQUEST_PROFILE_LIST, &[]).unwrap();
        let (_, pid, payload) = read_packet(&mut client);
        assert_eq!(pid, PKT_REQUEST_PROFILE_LIST);
        assert_eq!(payload, vec![6, 0, 0, 0, 0, 0]);

        write_packet(&mut client, 0, PKT_REQUEST_PLUGIN_LIST, &[]).unwrap();
        let (_, pid, payload) = read_packet(&mut client);
        assert_eq!(pid, PKT_REQUEST_PLUGIN_LIST);
        assert_eq!(payload, vec![6, 0, 0, 0, 0, 0]);

        // 4. Client name
        write_packet(&mut client, 0, PKT_SET_CLIENT_NAME, b"Artemis2\0").unwrap();

        // 5. UPDATE_LEDS
        let mut p_leds = Vec::with_capacity(6 + LED_COUNT * 4);
        p_leds.extend_from_slice(&((6 + LED_COUNT * 4) as u32).to_le_bytes());
        p_leds.extend_from_slice(&(LED_COUNT as u16).to_le_bytes());
        for i in 0..LED_COUNT {
            p_leds.extend_from_slice(&[if i == 0 { 255 } else { 10 }, 20, 30, 0]);
        }
        write_packet(&mut client, 0, PKT_UPDATE_LEDS, &p_leds).unwrap();
        let LightCmd::DirectFrame(f1) = light_rx.recv_timeout(Duration::from_secs(2)).unwrap() else {
            panic!("expected DirectFrame");
        };
        assert_eq!(f1[0], [255, 20, 30]);
        assert_eq!(f1[1], [10, 20, 30]);

        // 6. Test UPDATE_ZONE_LEDS
        let mut p_zone = Vec::with_capacity(10 + 2 * 4);
        p_zone.extend_from_slice(&((10 + 8) as u32).to_le_bytes());
        p_zone.extend_from_slice(&0u32.to_le_bytes()); // zone_idx
        p_zone.extend_from_slice(&2u16.to_le_bytes());
        p_zone.extend_from_slice(&[1, 2, 3, 0, 4, 5, 6, 0]);
        write_packet(&mut client, 0, PKT_UPDATE_ZONE_LEDS, &p_zone).unwrap();
        let LightCmd::DirectFrame(f2) = light_rx.recv_timeout(Duration::from_secs(2)).unwrap() else {
            panic!("expected DirectFrame");
        };
        assert_eq!(f2[0], [1, 2, 3]);
        assert_eq!(f2[1], [4, 5, 6]);

        // 7. Test UPDATE_SINGLE_LED
        let mut p_single = Vec::with_capacity(8);
        p_single.extend_from_slice(&5i32.to_le_bytes());
        p_single.extend_from_slice(&[11, 22, 33, 0]);
        write_packet(&mut client, 0, PKT_UPDATE_SINGLE_LED, &p_single).unwrap();
        let LightCmd::DirectFrame(f3) = light_rx.recv_timeout(Duration::from_secs(2)).unwrap() else {
            panic!("expected DirectFrame");
        };
        assert_eq!(f3[5], [11, 22, 33]);

        // Close client & verify Connected event carried client name
        drop(client);
        stop.store(true, Ordering::Relaxed);
        srv.join().unwrap();

        let mut saw_name = false;
        while let Ok(evt) = evt_rx.try_recv() {
            if matches!(evt, OpenRgbEvent::Connected(ref n) if n == "Artemis2") {
                saw_name = true;
            }
        }
        assert!(saw_name, "expected OpenRgbEvent::Connected(\"Artemis2\")");
    }
}
