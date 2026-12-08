//! The settings page (Ctrl+O): Wi-Fi networks, and where Syncthing's own settings page is.
//!
//! Talks to wpa_supplicant over its control socket (one datagram per command, plain text).
//! Joining a network gives it the highest priority, so the most recently chosen network wins
//! when several saved ones are in range. Passwords are never stored: wpa_supplicant gets the
//! derived key (PBKDF2-SHA1, as WPA2 defines it).

use super::*;
use std::os::unix::net::UnixDatagram;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

pub(super) const CTRL: &str = "/run/wpa_supplicant/wlan0";
const DHCP_PID: &str = "/run/udhcpc.wlan0.pid";
const REFRESH: Duration = Duration::from_secs(2);
const SCAN_EVERY: Duration = Duration::from_secs(10);

struct Ctrl {
    sock: UnixDatagram,
    local: PathBuf,
}

impl Ctrl {
    fn open(path: &Path) -> io::Result<Ctrl> {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let local = std::env::temp_dir().join(format!("notes-wpa-{}-{n}", std::process::id()));
        let _ = fs::remove_file(&local);
        let sock = UnixDatagram::bind(&local)?;
        let ctrl = Ctrl { sock, local };
        ctrl.sock.connect(path)?;
        ctrl.sock.set_read_timeout(Some(Duration::from_secs(2)))?;
        Ok(ctrl)
    }

    fn cmd(&self, c: &str) -> io::Result<String> {
        self.sock.send(c.as_bytes())?;
        let mut buf = vec![0u8; 32768];
        loop {
            let n = self.sock.recv(&mut buf)?;
            if !buf[..n].starts_with(b"<") {
                // "<N>..." would be an event; we never attach, but skip them anyway
                return Ok(String::from_utf8_lossy(&buf[..n]).into_owned());
            }
        }
    }

    fn ok(&self, c: &str) -> io::Result<()> {
        let r = self.cmd(c)?;
        if r.trim() == "OK" {
            Ok(())
        } else {
            Err(io::Error::other(format!("{}: {}", c.split(' ').next().unwrap_or(c), r.trim())))
        }
    }
}

impl Drop for Ctrl {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.local);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Security {
    Open,
    Psk,
    Unsupported, // WPA3-only, WEP, enterprise
}

#[derive(Clone, Debug, PartialEq)]
struct Net {
    ssid: Vec<u8>,
    signal: Option<i32>,        // dBm; None: not in range
    security: Security,
    saved: Option<u32>,         // wpa_supplicant's network id
    current: bool,
    failed: bool,               // wpa_supplicant gave up for now (wrong password, mostly)
}

/// undo wpa_supplicant's printf_encode (\\ \" \e \n \r \t \xHH)
fn decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            i += 1;
            match b[i] {
                b'n' => out.push(b'\n'),
                b'r' => out.push(b'\r'),
                b't' => out.push(b'\t'),
                b'e' => out.push(0x1b),
                b'x' if i + 2 < b.len() => {
                    match u8::from_str_radix(&s[i + 1..i + 3], 16) {
                        Ok(v) => {
                            out.push(v);
                            i += 2;
                        }
                        Err(_) => out.push(b'x'),
                    }
                }
                c => out.push(c),
            }
        } else {
            out.push(b[i]);
        }
        i += 1;
    }
    out
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// the WPA2 pre-shared key for a passphrase
fn psk(passphrase: &[u8], ssid: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(passphrase, ssid, 4096, &mut key);
    key
}

fn security(flags: &str) -> Security {
    if flags.contains("PSK") {
        Security::Psk
    } else if flags.contains("WPA") || flags.contains("RSN") || flags.contains("WEP") {
        Security::Unsupported
    } else {
        Security::Open
    }
}

/// one entry per name, strongest first, the connected one on top, saved ones out of range last
fn merge(status: &str, networks: &str, scan: &str) -> Vec<Net> {
    let mut nets: Vec<Net> = Vec::new();
    for line in scan.lines().skip(1) {
        let f: Vec<&str> = line.splitn(5, '\t').collect();
        if f.len() < 5 || f[4].is_empty() {
            continue; // hidden network
        }
        let ssid = decode(f[4]);
        let signal = f[2].parse().ok();
        match nets.iter_mut().find(|n| n.ssid == ssid) {
            Some(n) => n.signal = n.signal.max(signal),
            None => nets.push(Net { ssid, signal, security: security(f[3]), saved: None, current: false, failed: false }),
        }
    }
    let completed = status.lines().any(|l| l == "wpa_state=COMPLETED");
    for line in networks.lines().skip(1) {
        let f: Vec<&str> = line.splitn(4, '\t').collect();
        let (Some(id), Some(ssid)) = (f.first().and_then(|id| id.parse().ok()), f.get(1)) else { continue };
        let flags = f.get(3).copied().unwrap_or("");
        let ssid = decode(ssid);
        let i = match nets.iter().position(|n| n.ssid == ssid) {
            Some(i) => i,
            None => {
                nets.push(Net { ssid, signal: None, security: Security::Psk, saved: None, current: false, failed: false });
                nets.len() - 1
            }
        };
        nets[i].saved = Some(id);
        nets[i].current = completed && flags.contains("[CURRENT]");
        nets[i].failed = flags.contains("[TEMP-DISABLED]");
    }
    nets.sort_by(|a, b| {
        b.current.cmp(&a.current)
            .then(b.signal.is_some().cmp(&a.signal.is_some()))
            .then(b.signal.cmp(&a.signal))
            .then(a.ssid.cmp(&b.ssid))
    });
    nets
}

fn field<'a>(status: &'a str, key: &str) -> Option<&'a str> {
    status.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
}

pub(super) enum Done {
    Stay,
    Close,
}

pub(super) struct Wifi {
    ctrl: Option<Ctrl>,
    status: String,
    nets: Vec<Net>,
    sel: usize,
    scroll: usize,
    password: Option<(Net, Vec<u8>)>,
    forget: Option<Net>,
    message: String,
    refresh_at: Instant,
    scan_at: Instant,
}

impl Wifi {
    pub(super) fn open(path: &Path) -> Wifi {
        let mut w = Wifi::empty(Ctrl::open(path).ok());
        if w.ctrl.is_none() {
            w.message = "No Wi-Fi: no wireless device, or wpa_supplicant isn't running.".into();
        }
        w.refresh();
        w
    }

    fn empty(ctrl: Option<Ctrl>) -> Wifi {
        let now = Instant::now();
        Wifi {
            ctrl,
            status: String::new(),
            nets: Vec::new(),
            sel: 0,
            scroll: 0,
            password: None,
            forget: None,
            message: String::new(),
            refresh_at: now,
            scan_at: now,
        }
    }

    /// for `notes --shot`: the page from canned wpa_supplicant replies
    pub(super) fn sample(status: &str, networks: &str, scan: &str) -> Wifi {
        let mut w = Wifi::empty(None);
        w.status = status.into();
        w.nets = merge(status, networks, scan);
        w
    }

    pub(super) fn timeout(&self) -> i32 {
        if self.ctrl.is_none() {
            return -1;
        }
        self.refresh_at.saturating_duration_since(Instant::now()).as_millis() as i32
    }

    /// new scan results and connection state; keeps the selected network selected
    pub(super) fn refresh(&mut self) {
        let now = Instant::now();
        self.refresh_at = now + REFRESH;
        let Some(c) = &self.ctrl else { return };
        if now >= self.scan_at {
            let _ = c.cmd("SCAN"); // FAIL-BUSY while a scan runs: fine
            self.scan_at = now + SCAN_EVERY;
        }
        let (Ok(status), Ok(networks), Ok(scan)) = (c.cmd("STATUS"), c.cmd("LIST_NETWORKS"), c.cmd("SCAN_RESULTS")) else {
            self.message = "wpa_supplicant isn't answering.".into();
            return;
        };
        let keep = self.nets.get(self.sel).map(|n| n.ssid.clone());
        self.status = status;
        self.nets = merge(&self.status, &networks, &scan);
        self.sel = keep
            .and_then(|s| self.nets.iter().position(|n| n.ssid == s))
            .unwrap_or(0)
            .min(self.nets.len().saturating_sub(1));
    }

    pub(super) fn key(&mut self, k: Key) -> Done {
        if let Some((net, mut typed)) = self.password.take() {
            match k {
                Key::Byte(c) => typed.push(c),
                Key::Bksp => {
                    typed.pop();
                }
                Key::WordBack => typed.clear(),
                Key::Esc => {
                    self.message.clear();
                    return Done::Stay;
                }
                Key::Enter if !(8..=63).contains(&typed.len()) => {
                    self.message = "A Wi-Fi password has 8 to 63 characters.".into()
                }
                Key::Enter => {
                    self.message.clear();
                    self.add(&net, Some(&typed));
                    return Done::Stay;
                }
                _ => {}
            }
            self.password = Some((net, typed));
            return Done::Stay;
        }
        if let Some(net) = self.forget.take() {
            self.message.clear();
            if k == Key::Enter {
                self.remove(&net);
            }
            return Done::Stay;
        }
        let last = self.nets.len().saturating_sub(1);
        match k {
            Key::Esc | Key::Settings | Key::Search => return Done::Close,
            Key::Up => self.sel = self.sel.saturating_sub(1),
            Key::Down => self.sel = (self.sel + 1).min(last),
            Key::PgUp => self.sel = self.sel.saturating_sub(4),
            Key::PgDn => self.sel = (self.sel + 4).min(last),
            Key::Enter => {
                self.message.clear();
                let Some(net) = self.nets.get(self.sel).cloned() else { return Done::Stay };
                match (net.saved, net.security) {
                    _ if net.current => {}
                    (Some(id), _) => self.join(id, &net),
                    (None, Security::Open) => self.add(&net, None),
                    (None, Security::Psk) => self.password = Some((net, Vec::new())),
                    (None, Security::Unsupported) => {
                        self.message = "Not supported: only WPA2 or open networks.".into()
                    }
                }
            }
            Key::DeleteNote => {
                if let Some(net) = self.nets.get(self.sel).filter(|n| n.saved.is_some()) {
                    self.message = format!("Forget {}? Enter forgets, Esc cancels.", String::from_utf8_lossy(&net.ssid));
                    self.forget = Some(net.clone());
                }
            }
            _ => {}
        }
        Done::Stay
    }

    fn add(&mut self, net: &Net, password: Option<&[u8]>) {
        let Some(c) = &self.ctrl else { return };
        let r = (|| {
            let id: u32 = c.cmd("ADD_NETWORK")?.trim().parse().map_err(|_| io::Error::other("ADD_NETWORK failed"))?;
            c.ok(&format!("SET_NETWORK {id} ssid {}", hex(&net.ssid)))?;
            match password {
                Some(p) => c.ok(&format!("SET_NETWORK {id} psk {}", hex(&psk(p, &net.ssid))))?,
                None => c.ok(&format!("SET_NETWORK {id} key_mgmt NONE"))?,
            }
            Ok::<u32, io::Error>(id)
        })();
        match r {
            Ok(id) => self.join(id, net),
            Err(e) => self.message = format!("Could not add the network ({e})."),
        }
    }

    /// prefer this network over the other saved ones, connect, save the list
    fn join(&mut self, id: u32, net: &Net) {
        let Some(c) = &self.ctrl else { return };
        let r = (|| {
            let top = self.nets.iter().filter_map(|n| n.saved).filter(|&other| other != id)
                .filter_map(|other| c.cmd(&format!("GET_NETWORK {other} priority")).ok()?.trim().parse::<i32>().ok())
                .max()
                .unwrap_or(0);
            c.ok(&format!("SET_NETWORK {id} priority {}", top + 1))?;
            c.ok(&format!("ENABLE_NETWORK {id}"))?;
            c.ok("REASSOCIATE")?;
            c.ok("SAVE_CONFIG")
        })();
        match r {
            Ok(()) => {
                self.message = format!("Connecting to {}…", String::from_utf8_lossy(&net.ssid));
                renew_dhcp();
            }
            Err(e) => self.message = format!("Could not connect ({e})."),
        }
        self.refresh();
    }

    fn remove(&mut self, net: &Net) {
        let (Some(c), Some(id)) = (&self.ctrl, net.saved) else { return };
        if let Err(e) = c.ok(&format!("REMOVE_NETWORK {id}")).and_then(|_| c.ok("SAVE_CONFIG")) {
            self.message = format!("Could not forget the network ({e}).");
        }
        self.refresh();
    }

    pub(super) fn render(&mut self, ed: &mut Ed, show_shortcuts: bool) {
        let cv = &mut ed.cv;
        cv.back.fill(BG);
        let (left, colw, top) = (ed.left, ed.colw, ed.top);
        let bottom = cv.h - top / 3;
        // by address: few routers resolve the name the Mac gives them
        let sync = match field(&self.status, "ip_address") {
            Some(ip) => format!("SYNC SETTINGS  HTTPS://{ip}:8384"),
            None => "SYNC SETTINGS  NEED A NETWORK".into(),
        };
        cv.label(&sync, left, top / 2, colw);

        if let Some((net, typed)) = &self.password {
            let title = format!("Password for {}", String::from_utf8_lossy(&net.ssid));
            cv.draw_clipped(title.as_bytes(), left, top + 30, FG, colw);
            cv.draw_clipped("*".repeat(typed.len()).as_bytes(), left, top + 70, FG, colw);
            cv.draw_clipped(self.message.as_bytes(), left, top + 110, FG, colw);
            if show_shortcuts {
                cv.label("ENTER CONNECT   ESC BACK", left, bottom, colw);
            }
            return;
        }

        let ascent = cv.font.ascent;
        cv.draw_text(b"Wi-Fi", left, top + ascent, FG);
        let rows = ((cv.h - 2 * top - SEARCH_HEADER_HEIGHT) / RESULT_ROW_HEIGHT).max(1) as usize;
        self.scroll = self.scroll.min(self.sel).max((self.sel + 1).saturating_sub(rows));
        let results_top = top + SEARCH_HEADER_HEIGHT;
        if self.nets.is_empty() && self.ctrl.is_some() {
            cv.label("SEARCHING", left, results_top + ascent + RESULT_TOP_PADDING, colw);
        }
        for k in self.scroll..self.nets.len().min(self.scroll + rows) {
            let net = &self.nets[k];
            let y = results_top + (k - self.scroll) as i32 * RESULT_ROW_HEIGHT;
            if k == self.sel {
                cv.fill(left, y, colw, SELECTION_RULE_HEIGHT, FG);
            }
            let base = y + ascent + RESULT_TOP_PADDING;
            cv.draw_clipped(&net.ssid, left, base, FG, colw);
            cv.label(&detail(net, &self.status), left, base + EXCERPT_LINE_HEIGHT, colw);
        }
        if !self.message.is_empty() {
            cv.draw_clipped(self.message.as_bytes(), left, bottom, FG, colw);
        } else if show_shortcuts {
            cv.label("ENTER CONNECT   CTRL+D FORGET   ESC BACK", left, bottom, colw);
        }
    }
}

fn detail(net: &Net, status: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    if net.current {
        parts.push(match field(status, "ip_address") {
            Some(ip) => format!("CONNECTED  ·  {ip}"),
            None => "CONNECTED  ·  WAITING FOR AN ADDRESS".into(),
        });
    } else if net.failed {
        parts.push("COULD NOT CONNECT".into());
    } else if net.saved.is_some() {
        parts.push("SAVED".into());
    }
    parts.push(match net.signal {
        None => "NOT IN RANGE".into(),
        Some(s) if s >= -60 => "STRONG".into(),
        Some(s) if s >= -72 => "GOOD".into(),
        Some(_) => "WEAK".into(),
    });
    if net.saved.is_none() {
        parts.push(match net.security {
            Security::Open => "OPEN".into(),
            Security::Psk => "PASSWORD".into(),
            Security::Unsupported => "NOT SUPPORTED".into(),
        });
    }
    parts.join("  ·  ")
}

/// a new network needs a new address: drop the lease, ask again
fn renew_dhcp() {
    let Ok(pid) = fs::read_to_string(DHCP_PID) else { return };
    let Ok(pid) = pid.trim().parse::<libc::pid_t>() else { return };
    unsafe {
        libc::kill(pid, libc::SIGUSR2);
        libc::kill(pid, libc::SIGUSR1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    const STATUS: &str = "bssid=aa:bb:cc:dd:ee:01\nssid=Home\nid=0\nwpa_state=COMPLETED\nip_address=192.168.1.23\n";
    const NETWORKS: &str = "network id / ssid / bssid / flags\n0\tHome\tany\t[CURRENT]\n1\tCafe \\\"Ost\\\"\tany\t\n";
    const SCAN: &str = "bssid / frequency / signal level / flags / ssid\n\
        aa:bb:cc:dd:ee:01\t5180\t-48\t[WPA2-PSK-CCMP][ESS]\tHome\n\
        aa:bb:cc:dd:ee:02\t2412\t-80\t[WPA2-PSK-CCMP][ESS]\tHome\n\
        aa:bb:cc:dd:ee:03\t2437\t-65\t[WPA2-PSK-CCMP][ESS]\tFriend\n\
        aa:bb:cc:dd:ee:04\t2462\t-70\t[ESS]\tTrain\n\
        aa:bb:cc:dd:ee:05\t2462\t-75\t[RSN-SAE-CCMP][ESS]\tWPA3 only\n\
        aa:bb:cc:dd:ee:06\t2462\t-55\t[WPA2-PSK-CCMP][ESS]\t\n";

    #[test]
    fn psk_matches_the_802_11i_test_vector() {
        assert_eq!(hex(&psk(b"password", b"IEEE")), "f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e");
    }

    #[test]
    fn decodes_escaped_ssids() {
        assert_eq!(decode(r#"Cafe \"Ost\""#), b"Cafe \"Ost\"");
        assert_eq!(decode(r"a\\b\x41\tc"), b"a\\bA\tc");
        assert_eq!(decode(r"end\x4"), b"end\\x4".iter().copied().filter(|&c| c != b'\\').collect::<Vec<_>>());
    }

    #[test]
    fn merges_scan_and_saved_networks() {
        let nets = merge(STATUS, NETWORKS, SCAN);
        let names: Vec<_> = nets.iter().map(|n| String::from_utf8_lossy(&n.ssid).into_owned()).collect();
        assert_eq!(names, ["Home", "Friend", "Train", "WPA3 only", "Cafe \"Ost\""]);
        assert!(nets[0].current && nets[0].saved == Some(0) && nets[0].signal == Some(-48));
        assert_eq!(nets[2].security, Security::Open);
        assert_eq!(nets[3].security, Security::Unsupported);
        assert_eq!((nets[4].saved, nets[4].signal), (Some(1), None));
        assert_eq!(detail(&nets[0], STATUS), "CONNECTED  ·  192.168.1.23  ·  STRONG");
        assert_eq!(detail(&nets[1], STATUS), "GOOD  ·  PASSWORD");
        assert_eq!(detail(&nets[4], STATUS), "SAVED  ·  NOT IN RANGE");
    }

    /// a stand-in wpa_supplicant: canned replies, every command recorded
    fn fake() -> (tempfile::TempDir, Arc<Mutex<Vec<String>>>, Wifi) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wlan0");
        let server = UnixDatagram::bind(&path).unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok((n, from)) = server.recv_from(&mut buf) {
                let c = String::from_utf8_lossy(&buf[..n]).into_owned();
                let reply = match c.split(' ').next().unwrap() {
                    "STATUS" => STATUS.into(),
                    "LIST_NETWORKS" => NETWORKS.into(),
                    "SCAN_RESULTS" => SCAN.into(),
                    "ADD_NETWORK" => "2\n".into(),
                    "GET_NETWORK" => if c.starts_with("GET_NETWORK 0") { "5\n" } else { "0\n" }.to_string(),
                    _ => "OK\n".to_string(),
                };
                seen.lock().unwrap().push(c);
                let _ = server.send_to(reply.as_bytes(), from.as_pathname().unwrap());
            }
        });
        let w = Wifi::open(&path);
        (dir, log, w)
    }

    fn sent(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        std::mem::take(&mut *log.lock().unwrap())
    }

    #[test]
    fn joining_a_new_network_stores_the_key_not_the_password() {
        let (_dir, log, mut w) = fake();
        sent(&log);
        w.key(Key::Down); // Friend
        w.key(Key::Enter);
        assert!(w.password.is_some());
        for c in b"short" {
            w.key(Key::Byte(*c));
        }
        w.key(Key::Enter);
        assert!(w.message.contains("8 to 63"));
        assert!(sent(&log).is_empty());
        for c in b" enough" {
            w.key(Key::Byte(*c));
        }
        w.key(Key::Enter);
        let cmds = sent(&log);
        let key = hex(&psk(b"short enough", b"Friend"));
        assert_eq!(cmds[..9], [
            "ADD_NETWORK".to_string(),
            format!("SET_NETWORK 2 ssid {}", hex(b"Friend")),
            format!("SET_NETWORK 2 psk {key}"),
            "GET_NETWORK 0 priority".into(),
            "GET_NETWORK 1 priority".into(),
            "SET_NETWORK 2 priority 6".into(),
            "ENABLE_NETWORK 2".into(),
            "REASSOCIATE".into(),
            "SAVE_CONFIG".into(),
        ]);
        assert!(!cmds.iter().any(|c| c.contains("short enough")));
    }

    #[test]
    fn open_networks_join_without_a_password_and_unsupported_ones_not_at_all() {
        let (_dir, log, mut w) = fake();
        sent(&log);
        w.key(Key::Down);
        w.key(Key::Down); // Train, open
        w.key(Key::Enter);
        assert!(sent(&log).contains(&"SET_NETWORK 2 key_mgmt NONE".to_string()));
        w.key(Key::Down); // WPA3 only
        w.key(Key::Enter);
        assert!(w.message.starts_with("Not supported"));
        assert!(!sent(&log).iter().any(|c| c == "ADD_NETWORK"));
    }

    #[test]
    fn forgetting_needs_enter() {
        let (_dir, log, mut w) = fake();
        sent(&log);
        w.key(Key::DeleteNote);
        w.key(Key::Esc);
        assert!(sent(&log).iter().all(|c| !c.starts_with("REMOVE_NETWORK")));
        assert!(matches!(w.key(Key::Esc), Done::Close));
        w.key(Key::DeleteNote);
        w.key(Key::Enter);
        let cmds = sent(&log);
        assert!(cmds.contains(&"REMOVE_NETWORK 0".to_string()) && cmds.contains(&"SAVE_CONFIG".to_string()));
    }
}
