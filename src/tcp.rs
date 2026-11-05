//! TCP: üçlü el sıkışma, veri aktarımı (MSS ve alıcı penceresi), kümülatif ACK, zaman aşımıyla yeniden gönderim
//! (go-back-N), FIN ile kapanış, RST ve `SOCK_STREAM` soketleri. Tıkanıklık denetimi, seçmeli ACK, pencere
//! ölçekleme ve sırasız segment tamponlama yoktur (ayrıntı: docs/notes/m15-tcp.md).
//!
//! Kurallar: Segmentler bağlantı kilidi altında üretilir (`build_output`), kilit BIRAKILDIKTAN sonra `net::send_ip`
//! ile gönderilir (ARP çözümü uyuyabilir). Kilit sırası: CONNS/LISTENERS asla bir `tcb` kilidi tutulurken alınmaz.
//! Uyandırma (`wake_all`) her zaman kilit dışında yapılır. `Drop` ağ gönderimi yapmaz; yalnızca bayrak kurar,
//! `tick()` (netd her vuruşta çağırır) FIN/RST'yi gönderir.

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};

use crate::files::Handle;
use crate::net;
use crate::sync::SpinLock;
use crate::syscall::{EADDRINUSE, EINTR, EINVAL, EPIPE, ETIMEDOUT};
use crate::syscall::{ECONNREFUSED, ECONNRESET, EISCONN, ENOTCONN};
use crate::vfs::Errno;
use crate::waitqueue::WaitQueue;
use crate::pit;

const FIN: u8 = 0x01;
const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const PSH: u8 = 0x08;
const ACK: u8 = 0x10;

/// Gönderdiğimiz en büyük segment verisi (Ethernet MTU 1500 - IP 20 - TCP 20).
const MSS: usize = 1460;
const DEFAULT_PEER_MSS: usize = 536;
const RECV_CAP: usize = 32 * 1024;
const SEND_CAP: usize = 64 * 1024;
const INITIAL_RTO: u64 = 100; // vuruş (1 sn)
/// Başlangıç tıkanıklık penceresi (RFC 6928): 10 segment.
const INITIAL_CWND_SEGMENTS: u32 = 10;
/// Tıkanıklık penceresi üst sınırı (bayt).
const MAX_CWND: u32 = 1 << 20;
const MAX_RTO: u64 = 800; // 8 sn
const MAX_RETRIES: u32 = 6;
const TIME_WAIT_TICKS: u64 = 100;
const LINGER_TICKS: u64 = 3000;
const MAX_BACKLOG: usize = 16;
const FIRST_EPHEMERAL_PORT: u16 = 49152;
pub const PROTOCOL_TCP: u8 = 6;

static CONNS: SpinLock<Vec<Arc<Conn>>> = SpinLock::new(Vec::new());
static LISTENERS: SpinLock<Vec<Arc<Listener>>> = SpinLock::new(Vec::new());
static NEXT_PORT: AtomicU16 = AtomicU16::new(FIRST_EPHEMERAL_PORT);
static ISS_COUNTER: AtomicU32 = AtomicU32::new(0x1234_5678);

// Test düğmesi: TCP segmentleri (gelen ve giden) ortalama her N'de bir düşürülür; sayaçlar yeniden gönderimi gösterir.
// Kayıp sabit tohumlu sözde rastgeledir: kesinlikle periyodik (her N. olay) bir desen, olay sırası sabitlendiğinde aynı
// segmenti her yeniden gönderimde düşürüp bağlantıyı dakikalarca kilitleyebiliyordu (gerçek ağlarda kayıp rastgeledir).
static LOSS_EVERY: AtomicU32 = AtomicU32::new(0);
static LOSS_STATE: AtomicU32 = AtomicU32::new(0x2545_F491);
static RETRANSMITS: AtomicU32 = AtomicU32::new(0);
static DROPPED: AtomicU32 = AtomicU32::new(0);
/// Tıkanıklık denetimi sayaçları (`tcpstats`): hızlı yeniden gönderim, zaman aşımı, ulaşılan en büyük cwnd, son ssthresh.
static FAST_RETRANSMITS: AtomicU32 = AtomicU32::new(0);
static TIMEOUTS: AtomicU32 = AtomicU32::new(0);
static PEAK_CWND: AtomicU32 = AtomicU32::new(0);
static LAST_SSTHRESH: AtomicU32 = AtomicU32::new(0);

/// `every` > 0 ise her `every`. TCP segmenti düşürülür (0: kapalı).
pub fn set_loss(every: u32) {
    LOSS_EVERY.store(every, Ordering::Relaxed);
    LOSS_STATE.store(0x2545_F491, Ordering::Relaxed);
}

/// (yeniden gönderim sayısı, düşürülen segment sayısı)
/// (yeniden gönderim, hızlı yeniden gönderim, zaman aşımı, en büyük cwnd, son ssthresh)
pub fn congestion_stats() -> [u32; 5] {
    [
        RETRANSMITS.load(Ordering::Relaxed),
        FAST_RETRANSMITS.load(Ordering::Relaxed),
        TIMEOUTS.load(Ordering::Relaxed),
        PEAK_CWND.load(Ordering::Relaxed),
        LAST_SSTHRESH.load(Ordering::Relaxed),
    ]
}

pub fn stats() -> (u32, u32) {
    (RETRANSMITS.load(Ordering::Relaxed), DROPPED.load(Ordering::Relaxed))
}

fn lose() -> bool {
    let every = LOSS_EVERY.load(Ordering::Relaxed);
    if every == 0 {
        return false;
    }
    // xorshift32; düşük bitler yerine yüksek bitler kullanılır
    let mut state = LOSS_STATE.load(Ordering::Relaxed);
    state ^= state << 13;
    state ^= state >> 17;
    state ^= state << 5;
    LOSS_STATE.store(state, Ordering::Relaxed);
    let lost = (state >> 8) % every == 0;
    if lost {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
    lost
}

// ---- sıra numaraları (32 bit, sarmalı karşılaştırma) ----

fn seq_lt(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}
fn seq_le(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) <= 0
}
fn seq_gt(a: u32, b: u32) -> bool {
    seq_lt(b, a)
}
fn seq_ge(a: u32, b: u32) -> bool {
    !seq_lt(a, b)
}

fn new_iss() -> u32 {
    (pit::ticks() as u32).wrapping_mul(25_000).wrapping_add(ISS_COUNTER.fetch_add(64_000, Ordering::Relaxed))
}

// ---- segment kodlama ----

/// Sahte başlık (kaynak, hedef, 0, 6, uzunluk) + segment üzerinden sağlama toplamı. Doğru bir segmentte 0 çıkar.
fn tcp_checksum(source: [u8; 4], destination: [u8; 4], segment: &[u8]) -> u16 {
    let mut data = Vec::with_capacity(12 + segment.len());
    data.extend_from_slice(&source);
    data.extend_from_slice(&destination);
    data.extend_from_slice(&[0, PROTOCOL_TCP]);
    data.extend_from_slice(&(segment.len() as u16).to_be_bytes());
    data.extend_from_slice(segment);
    net::checksum(&data)
}

#[allow(clippy::too_many_arguments)]
fn build_segment(
    local_port: u16,
    remote_ip: [u8; 4],
    remote_port: u16,
    seq: u32,
    ack: u32,
    flags: u8,
    window: u32,
    data: &[u8],
    with_mss: bool,
) -> Vec<u8> {
    let header = if with_mss { 24 } else { 20 };
    let mut segment = Vec::with_capacity(header + data.len());
    segment.extend_from_slice(&local_port.to_be_bytes());
    segment.extend_from_slice(&remote_port.to_be_bytes());
    segment.extend_from_slice(&seq.to_be_bytes());
    segment.extend_from_slice(&ack.to_be_bytes());
    segment.push(((header / 4) as u8) << 4);
    segment.push(flags);
    segment.extend_from_slice(&(window.min(0xFFFF) as u16).to_be_bytes());
    segment.extend_from_slice(&[0, 0, 0, 0]); // sağlama toplamı, acil işaretçi
    if with_mss {
        segment.extend_from_slice(&[2, 4]);
        segment.extend_from_slice(&(MSS as u16).to_be_bytes());
    }
    segment.extend_from_slice(data);
    let sum = tcp_checksum(net::source_for(remote_ip), remote_ip, &segment);
    segment[16..18].copy_from_slice(&sum.to_be_bytes());
    segment
}

struct Segment<'a> {
    seq: u32,
    ack: u32,
    flags: u8,
    window: u32,
    mss: Option<usize>,
    data: &'a [u8],
}

fn parse_mss(options: &[u8]) -> Option<usize> {
    let mut index = 0;
    while index < options.len() {
        match options[index] {
            0 => break,
            1 => index += 1,
            kind => {
                let length = *options.get(index + 1)? as usize;
                if length < 2 {
                    return None;
                }
                if kind == 2 && length == 4 {
                    let value = u16::from_be_bytes([*options.get(index + 2)?, *options.get(index + 3)?]);
                    return Some(value as usize);
                }
                index += length;
            }
        }
    }
    None
}

// ---- bağlantı durumu ----

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    SynSent,
    SynReceived,
    Established,
    FinWait1,
    FinWait2,
    CloseWait,
    Closing,
    LastAck,
    TimeWait,
    Closed,
}

struct Tcb {
    state: State,
    iss: u32,
    /// Henüz onaylanmamış en eski sıra numarası; `send_buf`'ın ilk baytı budur.
    snd_una: u32,
    /// Bir sonraki gönderilecek sıra numarası (zaman aşımında `snd_una`'ya geri sarılır).
    snd_nxt: u32,
    /// Şimdiye dek gönderilmiş en yüksek sıra numarası (geri sarma sonrası gelen ACK'leri tanımak için).
    snd_max: u32,
    snd_wnd: u32,
    rcv_nxt: u32,
    peer_mss: usize,
    send_buf: VecDeque<u8>,
    recv_buf: VecDeque<u8>,
    fin_queued: bool,
    fin_sent: bool,
    fin_received: bool,
    ack_pending: bool,
    reset_pending: bool,
    /// Son bildirdiğimiz alım penceresi (pencere açılınca güncelleme göndermek için).
    advertised: u32,
    rto: u64,
    deadline: Option<u64>,
    retries: u32,
    /// Art arda gelen yinelenen ACK sayısı (3 olunca hızlı yeniden gönderim).
    dup_acks: u32,
    /// Reno tıkanıklık denetimi: pencere (bayt), yavaş başlangıç eşiği, hızlı kurtarma sürüyor mu ve `snd_max` anı
    /// (kurtarma, bu sıra numarası onaylanınca biter; kurtarma sürerken yinelenen ACK'ler yeniden gönderim tetiklemez).
    cwnd: u32,
    ssthresh: u32,
    in_recovery: bool,
    recover: u32,
    /// Sıfır pencere yoklaması zamanı geldi (zamanlayıcı kurar, `build_output` bir kez 1 baytlık yoklama yollar).
    probe_due: bool,
    error: Option<Errno>,
    app_closed: bool,
    /// TIME_WAIT süresi ya da uygulama kapattıktan sonraki bekleme sınırı.
    close_deadline: Option<u64>,
}

impl Tcb {
    fn new(state: State, iss: u32) -> Self {
        Self {
            state,
            iss,
            snd_una: iss,
            snd_nxt: iss,
            snd_max: iss,
            snd_wnd: 0,
            rcv_nxt: 0,
            peer_mss: DEFAULT_PEER_MSS,
            send_buf: VecDeque::new(),
            recv_buf: VecDeque::new(),
            fin_queued: false,
            fin_sent: false,
            fin_received: false,
            ack_pending: false,
            reset_pending: false,
            advertised: 0,
            rto: INITIAL_RTO,
            deadline: None,
            retries: 0,
            dup_acks: 0,
            cwnd: INITIAL_CWND_SEGMENTS * DEFAULT_PEER_MSS as u32,
            ssthresh: u32::MAX,
            in_recovery: false,
            recover: iss,
            probe_due: false,
            error: None,
            app_closed: false,
            close_deadline: None,
        }
    }

    /// Gönderilen segmentin boyutu (bayt).
    fn mss(&self) -> u32 {
        self.peer_mss.clamp(1, MSS) as u32
    }

    /// Uçuştaki (gönderilmiş ama onaylanmamış) bayt sayısı.
    fn flight(&self) -> u32 {
        self.snd_max.wrapping_sub(self.snd_una)
    }

    /// Kayıp algılandı: eşik uçuştaki verinin yarısına iner (en az 2 segment).
    fn halve_threshold(&mut self) {
        self.ssthresh = (self.flight() / 2).max(2 * self.mss());
        LAST_SSTHRESH.store(self.ssthresh, Ordering::Relaxed);
    }

    /// Yeni veri onaylandı: yavaş başlangıçta her ACK'te bir segment, tıkanıklık sakınmada RTT başına yaklaşık bir segment büyür.
    fn grow_window(&mut self, acked: u32) {
        let mss = self.mss();
        if self.cwnd < self.ssthresh {
            self.cwnd = self.cwnd.saturating_add(acked.min(mss));
        } else {
            self.cwnd = self.cwnd.saturating_add((mss as u64 * mss as u64 / self.cwnd.max(1) as u64).max(1) as u32);
        }
        self.cwnd = self.cwnd.min(MAX_CWND);
        PEAK_CWND.fetch_max(self.cwnd, Ordering::Relaxed);
    }

    /// Alım penceresi; küçük (< MSS) boşluklar bildirilmez (aptal pencere sendromunu önlemek için).
    fn recv_window(&self) -> u32 {
        let free = RECV_CAP.saturating_sub(self.recv_buf.len());
        if free < MSS.min(RECV_CAP / 2) { 0 } else { free as u32 }
    }

    fn arm(&mut self, now: u64) {
        if self.deadline.is_none() {
            self.deadline = Some(now + self.rto);
        }
    }

    fn synchronized(&self) -> bool {
        !matches!(self.state, State::SynSent | State::SynReceived | State::Closed)
    }

    fn enter_time_wait(&mut self, now: u64) {
        self.state = State::TimeWait;
        self.close_deadline = Some(now + TIME_WAIT_TICKS);
        self.deadline = None;
    }

    /// Gelen bir segmenti işler. SynReceived'den Established'a geçildiyse `true` döner.
    fn process(&mut self, seg: &Segment, now: u64) -> bool {
        match self.state {
            State::Closed => return false,
            State::SynSent => {
                self.process_syn_sent(seg);
                return false;
            }
            _ => {}
        }
        let mut established = false;
        if self.state == State::SynReceived {
            if seg.flags & RST != 0 {
                if seg.seq == self.rcv_nxt {
                    self.state = State::Closed;
                }
                return false;
            }
            if seg.flags & SYN != 0 {
                self.snd_nxt = self.iss; // SYN yeniden gelmiş: SYN-ACK'imiz kaybolmuş, tekrarla
                return false;
            }
            if seg.flags & ACK == 0 || seg.ack != self.iss.wrapping_add(1) {
                return false;
            }
            self.state = State::Established;
            self.snd_una = seg.ack;
            self.snd_wnd = seg.window;
            if seq_lt(self.snd_nxt, self.snd_una) {
                self.snd_nxt = self.snd_una;
            }
            if seq_lt(self.snd_max, self.snd_una) {
                self.snd_max = self.snd_una;
            }
            self.deadline = None;
            self.retries = 0;
            self.rto = INITIAL_RTO;
            established = true;
        } else {
            if seg.flags & RST != 0 {
                let window = self.recv_window().max(1);
                if seq_le(self.rcv_nxt, seg.seq) && seq_lt(seg.seq, self.rcv_nxt.wrapping_add(window)) {
                    self.error = Some(ECONNRESET);
                    self.state = State::Closed;
                }
                return false;
            }
            if seg.flags & SYN != 0 {
                self.ack_pending = true; // eski SYN (ya da SYN-ACK) tekrarı
                return false;
            }
            if seg.flags & ACK == 0 {
                return false;
            }
            if !self.process_ack(seg, now) {
                return false;
            }
        }
        self.process_data(seg, now);
        established
    }

    fn process_syn_sent(&mut self, seg: &Segment) {
        let ack_ok = seg.flags & ACK != 0 && seg.ack == self.iss.wrapping_add(1);
        if seg.flags & ACK != 0 && !ack_ok {
            return;
        }
        if seg.flags & RST != 0 {
            if ack_ok {
                self.error = Some(ECONNREFUSED);
                self.state = State::Closed;
            }
            return;
        }
        if seg.flags & SYN != 0 && ack_ok {
            self.rcv_nxt = seg.seq.wrapping_add(1);
            self.snd_una = seg.ack;
            self.snd_nxt = seg.ack;
            self.snd_max = seg.ack;
            self.snd_wnd = seg.window;
            self.peer_mss = seg.mss.unwrap_or(DEFAULT_PEER_MSS).clamp(64, MSS);
            self.cwnd = INITIAL_CWND_SEGMENTS * self.mss();
            self.state = State::Established;
            self.deadline = None;
            self.retries = 0;
            self.rto = INITIAL_RTO;
            self.ack_pending = true;
        }
    }

    /// ACK alanını işler. Segmentin geri kalanının (veri/FIN) işlenmesi gerekiyorsa `true`.
    fn process_ack(&mut self, seg: &Segment, now: u64) -> bool {
        if seq_gt(seg.ack, self.snd_max) {
            self.ack_pending = true; // henüz göndermediğimiz şeyi onaylıyor
            return false;
        }
        let duplicate = seg.ack == self.snd_una
            && seg.data.is_empty()
            && seg.flags & FIN == 0
            && seg.window == self.snd_wnd
            && self.snd_una != self.snd_max;
        if seq_le(self.snd_una, seg.ack) {
            self.snd_wnd = seg.window;
        }
        if duplicate && !self.in_recovery {
            self.dup_acks += 1;
            if self.dup_acks == 3 {
                // Hızlı yeniden gönderim: zaman aşımını beklemeden eksik parçadan başla (go-back-N).
                // Kayıp olayı başına bir kez: kurtarma `recover` onaylanana dek sürer, o sırada gelen yinelenen
                // ACK'ler (yeniden gönderilen kopyalara alıcının yanıtları) yeni bir yeniden gönderim tetiklemez.
                self.halve_threshold();
                self.cwnd = self.ssthresh;
                self.in_recovery = true;
                self.recover = self.snd_max;
                self.dup_acks = 0;
                self.snd_nxt = self.snd_una;
                self.fin_sent = false;
                self.deadline = None;
                RETRANSMITS.fetch_add(1, Ordering::Relaxed);
                FAST_RETRANSMITS.fetch_add(1, Ordering::Relaxed);
            }
        }
        if seq_lt(self.snd_una, seg.ack) {
            self.dup_acks = 0;
            let fin_seq = self.snd_una.wrapping_add(self.send_buf.len() as u32);
            let fin_acked = self.fin_queued && seg.ack == fin_seq.wrapping_add(1);
            let acked = seg.ack.wrapping_sub(self.snd_una) as usize;
            let data_acked = acked.min(self.send_buf.len());
            self.send_buf.drain(..data_acked);
            self.snd_una = seg.ack;
            if self.in_recovery {
                if seq_ge(seg.ack, self.recover) {
                    self.in_recovery = false; // kayıp olayı bitti
                    self.cwnd = self.ssthresh;
                }
            } else {
                self.grow_window(data_acked as u32);
            }
            if seq_lt(self.snd_nxt, self.snd_una) {
                self.snd_nxt = self.snd_una;
            }
            self.retries = 0;
            self.rto = INITIAL_RTO;
            self.deadline = if self.snd_una == self.snd_nxt { None } else { Some(now + self.rto) };
            if fin_acked {
                self.fin_sent = true;
                match self.state {
                    State::FinWait1 => self.state = State::FinWait2,
                    State::Closing => self.enter_time_wait(now),
                    State::LastAck => self.state = State::Closed,
                    _ => {}
                }
            }
        }
        true
    }

    fn process_data(&mut self, seg: &Segment, now: u64) {
        if !matches!(self.state, State::Established | State::FinWait1 | State::FinWait2) {
            // Karşı tarafın FIN'i zaten alındı (ya da kapandık): tekrarlanan veri/FIN'e yalnızca ACK
            if !seg.data.is_empty() || seg.flags & FIN != 0 {
                self.ack_pending = true;
            }
            return;
        }
        let mut data = seg.data;
        let mut fin = seg.flags & FIN != 0;
        if seq_lt(seg.seq, self.rcv_nxt) {
            let skip = self.rcv_nxt.wrapping_sub(seg.seq) as usize;
            self.ack_pending = true; // çift gelmiş veri: durumu yeniden bildir
            if skip > data.len() {
                fin = false;
                data = &[];
            } else {
                data = &data[skip..];
            }
        } else if seq_gt(seg.seq, self.rcv_nxt) {
            self.ack_pending = true; // sırasız: atılır, yinelenen ACK ile yeniden gönderim istenir
            return;
        }
        if !data.is_empty() {
            let free = RECV_CAP.saturating_sub(self.recv_buf.len());
            let take = data.len().min(free);
            self.recv_buf.extend(&data[..take]);
            self.rcv_nxt = self.rcv_nxt.wrapping_add(take as u32);
            self.ack_pending = true;
            if take < data.len() {
                fin = false; // sığmayan kısım atıldı; FIN sırası henüz gelmedi
            }
            if self.app_closed && take > 0 {
                self.reset_pending = true; // kapatılmış sokete veri geldi
            }
        }
        if fin {
            self.rcv_nxt = self.rcv_nxt.wrapping_add(1);
            self.fin_received = true;
            self.ack_pending = true;
            match self.state {
                State::Established => self.state = State::CloseWait,
                State::FinWait1 => self.state = State::Closing,
                State::FinWait2 => self.enter_time_wait(now),
                _ => {}
            }
        }
    }

    /// Zamanlayıcı: bekleme süreleri, uygulamanın kapatması ve yeniden gönderim.
    fn on_timer(&mut self, now: u64) {
        if self.state == State::Closed {
            return;
        }
        if self.close_deadline.is_some_and(|deadline| now >= deadline) {
            self.state = State::Closed;
            return;
        }
        if self.app_closed {
            match self.state {
                State::SynSent => {
                    self.state = State::Closed;
                    return;
                }
                State::SynReceived => self.reset_pending = true,
                State::Established | State::CloseWait => self.fin_queued = true,
                _ => {}
            }
        }
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            // Sıfır pencere yoklamaları deneme sayılmaz (karşı taraf canlı, yalnızca dolu).
            let probing = self.snd_wnd == 0 && self.synchronized();
            if !probing {
                self.retries += 1;
                if self.retries > MAX_RETRIES {
                    self.error = Some(ETIMEDOUT);
                    self.state = State::Closed;
                    return;
                }
            }
            self.snd_nxt = self.snd_una; // go-back-N
            self.fin_sent = false;
            self.dup_acks = 0;
            self.probe_due = probing;
            // Zaman aşımı: eşik yarıya, pencere tek segmente iner (yavaş başlangıç yeniden)
            if !probing {
                self.halve_threshold();
                self.cwnd = self.mss();
                self.in_recovery = false;
                TIMEOUTS.fetch_add(1, Ordering::Relaxed);
            }
            RETRANSMITS.fetch_add(1, Ordering::Relaxed);
            self.rto = (self.rto * 2).min(MAX_RTO);
            self.deadline = None; // build_output yeniden kurar
        }
    }
}

// ---- bağlantı ve dinleyici ----

pub struct Conn {
    local_port: u16,
    remote_ip: [u8; 4],
    remote_port: u16,
    listener: Option<Arc<Listener>>,
    tcb: SpinLock<Tcb>,
    waiters: WaitQueue,
}

pub struct Listener {
    port: u16,
    backlog: usize,
    queue: SpinLock<VecDeque<Arc<Conn>>>,
    waiters: WaitQueue,
    closed: AtomicBool,
}

impl Conn {
    fn new(local_port: u16, remote_ip: [u8; 4], remote_port: u16, listener: Option<Arc<Listener>>, tcb: Tcb) -> Arc<Self> {
        Arc::new(Self {
            local_port,
            remote_ip,
            remote_port,
            listener,
            tcb: SpinLock::new(tcb),
            waiters: WaitQueue::new(),
        })
    }

    fn segment(&self, seq: u32, ack: u32, flags: u8, window: u32, data: &[u8], with_mss: bool) -> Vec<u8> {
        build_segment(self.local_port, self.remote_ip, self.remote_port, seq, ack, flags, window, data, with_mss)
    }

    /// Gönderilecek tüm segmentleri üretir (veri, FIN, SYN/SYN-ACK, saf ACK, RST) ve durumu ilerletir.
    /// Yerel (loopback) bağlantılarda segmentler kilit ALTINDA hemen yerel kuyruğa konur ve boş liste döner: kilit
    /// bırakıldıktan sonra gönderen iki bağlam birbirini geçerse segmentler sırasız teslim edilir (yinelenen ACK çığı).
    /// Yerel kuyruğa koymak uyumaz, bu yüzden kilit altında yapılabilir.
    fn build_output(&self, t: &mut Tcb, now: u64) -> Vec<Vec<u8>> {
        let out = self.build_output_inner(t, now);
        if net::is_local(self.remote_ip) {
            for segment in out {
                if !lose() {
                    let _ = net::send_ip(self.remote_ip, PROTOCOL_TCP, &segment);
                }
            }
            return Vec::new();
        }
        out
    }

    fn build_output_inner(&self, t: &mut Tcb, now: u64) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if t.reset_pending {
            t.reset_pending = false;
            if t.state != State::Closed {
                if t.state != State::SynSent {
                    out.push(self.segment(t.snd_nxt, t.rcv_nxt, RST | ACK, 0, &[], false));
                }
                t.state = State::Closed;
            }
            return out;
        }
        let window = t.recv_window();
        match t.state {
            State::Closed => {}
            State::SynSent => {
                if t.snd_nxt == t.iss {
                    out.push(self.segment(t.iss, 0, SYN, window, &[], true));
                    t.snd_nxt = t.iss.wrapping_add(1);
                    t.snd_max = t.snd_nxt;
                    t.arm(now);
                }
            }
            State::SynReceived => {
                if t.snd_nxt == t.iss {
                    out.push(self.segment(t.iss, t.rcv_nxt, SYN | ACK, window, &[], true));
                    t.snd_nxt = t.iss.wrapping_add(1);
                    t.snd_max = t.snd_nxt;
                    t.arm(now);
                }
            }
            State::TimeWait => {}
            _ => {
                // Veri parçaları: pencere ve MSS ile sınırlı
                while !t.fin_sent {
                    let in_flight = t.snd_nxt.wrapping_sub(t.snd_una) as usize;
                    let sent_data = in_flight.min(t.send_buf.len());
                    let unsent = t.send_buf.len() - sent_data;
                    if unsent == 0 {
                        break;
                    }
                    if t.snd_wnd == 0 && in_flight == 0 {
                        // Sıfır pencere: yoklama yalnızca zamanlayıcı dolunca gider ve `snd_nxt`'yi İLERLETMEZ. Alıcı yoklama baytını
                        // (pencere sıfır) atar; ilerletilseydi pencere açılınca veri onun ardından sürer, alıcı atılan baytı bekler,
                        // sırasız veri ve yinelenen ACK'ler sahte hızlı yeniden gönderim üretirdi.
                        if t.probe_due {
                            t.probe_due = false;
                            let byte = t.send_buf[sent_data];
                            out.push(self.segment(t.snd_nxt, t.rcv_nxt, ACK, window, &[byte], false));
                        }
                        t.arm(now);
                        break;
                    }
                    let room = (t.snd_wnd.min(t.cwnd) as usize).saturating_sub(in_flight);
                    if room == 0 {
                        break;
                    }
                    let length = unsent.min(t.peer_mss).min(room);
                    let data: Vec<u8> = t.send_buf.range(sent_data..sent_data + length).copied().collect();
                    let last = sent_data + length == t.send_buf.len();
                    let flags = ACK | if last { PSH } else { 0 };
                    out.push(self.segment(t.snd_nxt, t.rcv_nxt, flags, window, &data, false));
                    t.snd_nxt = t.snd_nxt.wrapping_add(length as u32);
                    if seq_gt(t.snd_nxt, t.snd_max) {
                        t.snd_max = t.snd_nxt;
                    }
                    t.ack_pending = false;
                    t.arm(now);
                }
                // FIN: tüm veri gönderildikten sonra
                let can_fin = matches!(t.state, State::Established | State::CloseWait | State::FinWait1 | State::LastAck | State::Closing);
                if t.fin_queued && !t.fin_sent && can_fin {
                    let in_flight = t.snd_nxt.wrapping_sub(t.snd_una) as usize;
                    if in_flight.min(t.send_buf.len()) == t.send_buf.len() {
                        out.push(self.segment(t.snd_nxt, t.rcv_nxt, FIN | ACK, window, &[], false));
                        t.fin_sent = true;
                        t.snd_nxt = t.snd_nxt.wrapping_add(1);
                        if seq_gt(t.snd_nxt, t.snd_max) {
                            t.snd_max = t.snd_nxt;
                        }
                        t.ack_pending = false;
                        t.arm(now);
                        match t.state {
                            State::Established => t.state = State::FinWait1,
                            State::CloseWait => t.state = State::LastAck,
                            _ => {}
                        }
                    }
                }
            }
        }
        if t.ack_pending && out.is_empty() && matches!(t.state, State::Established | State::FinWait1 | State::FinWait2 | State::CloseWait | State::Closing | State::LastAck | State::TimeWait) {
            out.push(self.segment(t.snd_nxt, t.rcv_nxt, ACK, window, &[], false));
        }
        t.ack_pending = false;
        t.advertised = window;
        out
    }

    /// Kilit dışında: segmentleri ağa verir. İlk hatayı döndürür (yeniden gönderimler hatayı yok sayar).
    fn transmit(&self, segments: Vec<Vec<u8>>) -> Result<(), Errno> {
        let mut result = Ok(());
        for segment in segments {
            if lose() {
                continue;
            }
            if let Err(error) = net::send_ip(self.remote_ip, PROTOCOL_TCP, &segment) {
                result = result.and(Err(error));
            }
        }
        result
    }

    /// Bekleyen her şeyi (veri, FIN, ACK) üretip gönderir.
    fn flush(&self) -> Result<(), Errno> {
        let out = {
            let mut t = self.tcb.lock();
            self.build_output(&mut t, pit::ticks())
        };
        self.transmit(out)
    }

    fn on_segment(self: &Arc<Self>, seg: &Segment) {
        let now = pit::ticks();
        let (out, established) = {
            let mut t = self.tcb.lock();
            let established = t.process(seg, now);
            (self.build_output(&mut t, now), established)
        };
        if established {
            self.deliver_to_listener();
        }
        self.waiters.wake_all();
        crate::poll::notify();
        let _ = self.transmit(out);
    }

    /// Üçlü el sıkışması bitti: bağlantıyı dinleyicinin kabul kuyruğuna koyar.
    fn deliver_to_listener(self: &Arc<Self>) {
        let Some(listener) = &self.listener else {
            return;
        };
        if listener.closed.load(Ordering::Acquire) {
            self.abandon();
        } else {
            listener.queue.lock().push_back(self.clone());
            listener.waiters.wake_all();
            crate::poll::notify();
        }
    }

    /// Uygulama soketi bıraktı (`Drop`): ağ gönderimi yapmaz; FIN/RST'yi `tick()` gönderir.
    fn abandon(&self) {
        let mut t = self.tcb.lock();
        t.app_closed = true;
        if t.close_deadline.is_none() {
            t.close_deadline = Some(pit::ticks() + LINGER_TICKS);
        }
        if !t.recv_buf.is_empty() && t.synchronized() && t.state != State::TimeWait {
            t.reset_pending = true; // okunmamış veri varken kapatma: Linux gibi RST
        }
    }
}

// ---- tablo işlemleri ----

fn find_conn(local_port: u16, remote_ip: [u8; 4], remote_port: u16) -> Option<Arc<Conn>> {
    CONNS
        .lock()
        .iter()
        .find(|conn| conn.local_port == local_port && conn.remote_ip == remote_ip && conn.remote_port == remote_port)
        .cloned()
}

fn find_listener(port: u16) -> Option<Arc<Listener>> {
    LISTENERS.lock().iter().find(|listener| listener.port == port && !listener.closed.load(Ordering::Acquire)).cloned()
}

fn remove_conn(conn: &Arc<Conn>) {
    CONNS.lock().retain(|other| !Arc::ptr_eq(other, conn));
}

fn pick_ephemeral_port() -> Result<u16, Errno> {
    let listener_ports: Vec<u16> = LISTENERS.lock().iter().map(|listener| listener.port).collect();
    let conn_ports: Vec<u16> = CONNS.lock().iter().map(|conn| conn.local_port).collect();
    for _ in 0..=u16::MAX - FIRST_EPHEMERAL_PORT {
        let mut candidate = NEXT_PORT.fetch_add(1, Ordering::Relaxed);
        if candidate < FIRST_EPHEMERAL_PORT {
            candidate = FIRST_EPHEMERAL_PORT;
            NEXT_PORT.store(FIRST_EPHEMERAL_PORT + 1, Ordering::Relaxed);
        }
        if !listener_ports.contains(&candidate) && !conn_ports.contains(&candidate) {
            return Ok(candidate);
        }
    }
    Err(EADDRINUSE)
}

/// Kapalı/bilinmeyen bağlantıya gelen segmente RST ile yanıt verir.
fn send_reset(source: [u8; 4], source_port: u16, local_port: u16, seg: &Segment) {
    if seg.flags & RST != 0 {
        return;
    }
    let length = seg.data.len() as u32 + u32::from(seg.flags & SYN != 0) + u32::from(seg.flags & FIN != 0);
    let reply = if seg.flags & ACK != 0 {
        build_segment(local_port, source, source_port, seg.ack, 0, RST, 0, &[], false)
    } else {
        build_segment(local_port, source, source_port, 0, seg.seq.wrapping_add(length), RST | ACK, 0, &[], false)
    };
    let _ = net::send_ip(source, PROTOCOL_TCP, &reply);
}

/// Dinleyiciye gelen SYN: bağlantıyı SynReceived olarak açar ve SYN-ACK gönderir.
fn accept_syn(listener: Arc<Listener>, source: [u8; 4], source_port: u16, seg: &Segment) {
    let candidates: Vec<Arc<Conn>> = CONNS
        .lock()
        .iter()
        .filter(|conn| conn.listener.as_ref().is_some_and(|other| Arc::ptr_eq(other, &listener)))
        .cloned()
        .collect();
    let embryonic = candidates.iter().filter(|conn| conn.tcb.lock().state == State::SynReceived).count();
    if embryonic + listener.queue.lock().len() >= listener.backlog {
        return; // kuyruk dolu: SYN atılır, karşı taraf yeniden dener
    }
    let mut tcb = Tcb::new(State::SynReceived, new_iss());
    tcb.rcv_nxt = seg.seq.wrapping_add(1);
    tcb.snd_wnd = seg.window;
    tcb.peer_mss = seg.mss.unwrap_or(DEFAULT_PEER_MSS).clamp(64, MSS);
    tcb.cwnd = INITIAL_CWND_SEGMENTS * tcb.mss();
    let conn = Conn::new(listener.port, source, source_port, Some(listener), tcb);
    {
        let mut conns = CONNS.lock();
        if conns.iter().any(|other| other.local_port == conn.local_port && other.remote_ip == source && other.remote_port == source_port) {
            return;
        }
        conns.push(conn.clone());
    }
    let _ = conn.flush();
}

/// IPv4 yükünden gelen bir TCP segmenti (`net::handle_ipv4` çağırır).
pub fn handle_segment(source: [u8; 4], destination: [u8; 4], packet: &[u8]) {
    if packet.len() < 20 || tcp_checksum(source, destination, packet) != 0 {
        return;
    }
    if lose() {
        return;
    }
    let source_port = u16::from_be_bytes([packet[0], packet[1]]);
    let local_port = u16::from_be_bytes([packet[2], packet[3]]);
    let offset = (packet[12] >> 4) as usize * 4;
    if offset < 20 || offset > packet.len() {
        return;
    }
    let seg = Segment {
        seq: u32::from_be_bytes(packet[4..8].try_into().unwrap()),
        ack: u32::from_be_bytes(packet[8..12].try_into().unwrap()),
        flags: packet[13],
        window: u16::from_be_bytes([packet[14], packet[15]]) as u32,
        mss: parse_mss(&packet[20..offset]),
        data: &packet[offset..],
    };
    if let Some(conn) = find_conn(local_port, source, source_port) {
        let reusable = {
            let t = conn.tcb.lock();
            seg.flags & SYN != 0 && seg.flags & ACK == 0 && matches!(t.state, State::TimeWait | State::Closed)
        };
        if !reusable {
            if conn.tcb.lock().state == State::Closed {
                send_reset(source, source_port, local_port, &seg);
            } else {
                conn.on_segment(&seg);
            }
            return;
        }
        remove_conn(&conn); // TIME_WAIT'teki eski bağlantının yerine yenisi açılır
    }
    if seg.flags & RST != 0 {
        return;
    }
    if seg.flags & SYN != 0 && seg.flags & ACK == 0 {
        if let Some(listener) = find_listener(local_port) {
            accept_syn(listener, source, source_port, &seg);
            return;
        }
    }
    send_reset(source, source_port, local_port, &seg);
}

/// `netd` her vuruşta çağırır: zamanlayıcılar, yeniden gönderim, FIN/RST gönderimi ve kapanan bağlantıların temizliği.
pub fn tick() {
    let now = pit::ticks();
    let conns: Vec<Arc<Conn>> = CONNS.lock().clone();
    if conns.is_empty() {
        return;
    }
    let mut dead = Vec::new();
    for conn in conns {
        let (out, changed, closed) = {
            let mut t = conn.tcb.lock();
            let before = (t.state, t.error);
            t.on_timer(now);
            let out = conn.build_output(&mut t, now);
            (out, before != (t.state, t.error), t.state == State::Closed)
        };
        if changed {
            conn.waiters.wake_all();
            crate::poll::notify();
        }
        let _ = conn.transmit(out);
        if closed {
            dead.push(conn);
        }
    }
    if !dead.is_empty() {
        CONNS.lock().retain(|conn| !dead.iter().any(|other| Arc::ptr_eq(conn, other)));
    }
}

// ---- soket nesnesi ----

#[derive(Clone)]
enum Sock {
    Fresh,
    Bound(u16),
    Listening(Arc<Listener>),
    Connected(Arc<Conn>),
}

/// `SOCK_STREAM` soketi: `Fresh → Bound → Listening | Connected`.
pub struct TcpSocket {
    sock: SpinLock<Sock>,
}

impl TcpSocket {
    pub fn new() -> Self {
        Self { sock: SpinLock::new(Sock::Fresh) }
    }

    fn from_conn(conn: Arc<Conn>) -> Self {
        Self { sock: SpinLock::new(Sock::Connected(conn)) }
    }

    fn conn(&self) -> Result<Arc<Conn>, Errno> {
        match &*self.sock.lock() {
            Sock::Connected(conn) => Ok(conn.clone()),
            _ => Err(ENOTCONN),
        }
    }
}

impl Drop for TcpSocket {
    fn drop(&mut self) {
        let sock = self.sock.lock().clone();
        match sock {
            Sock::Listening(listener) => {
                listener.closed.store(true, Ordering::Release);
                LISTENERS.lock().retain(|other| !Arc::ptr_eq(other, &listener));
                let pending: Vec<Arc<Conn>> = listener.queue.lock().drain(..).collect();
                for conn in pending {
                    conn.abandon();
                }
            }
            Sock::Connected(conn) => conn.abandon(),
            _ => {}
        }
    }
}

impl Handle for TcpSocket {
    fn poll_mask(&self) -> u32 {
        use crate::poll::{POLLERR, POLLHUP, POLLIN, POLLOUT};
        let sock = self.sock.lock().clone();
        match sock {
            Sock::Fresh | Sock::Bound(_) => POLLOUT | POLLHUP,
            Sock::Listening(listener) => {
                if listener.queue.lock().is_empty() { 0 } else { POLLIN }
            }
            Sock::Connected(conn) => {
                let t = conn.tcb.lock();
                let mut mask = 0;
                if !t.recv_buf.is_empty() || t.fin_received || t.state == State::Closed {
                    mask |= POLLIN; // okuma 0 (dosya sonu) ya da hata döndürür
                }
                if matches!(t.state, State::Established | State::CloseWait) && !t.fin_queued && t.send_buf.len() < SEND_CAP {
                    mask |= POLLOUT;
                }
                if t.error.is_some() {
                    mask |= POLLERR;
                }
                if t.state == State::Closed || (t.fin_received && t.fin_queued) {
                    mask |= POLLHUP;
                }
                mask
            }
        }
    }

    fn read(&self, buffer: &mut [u8]) -> Result<usize, Errno> {
        let conn = self.conn()?;
        if buffer.is_empty() {
            return Ok(0);
        }
        let mut result: Option<Result<usize, Errno>> = None;
        let satisfied = conn.waiters.wait_until(|| {
            let mut t = conn.tcb.lock();
            if !t.recv_buf.is_empty() {
                let count = buffer.len().min(t.recv_buf.len());
                for (slot, byte) in buffer.iter_mut().zip(t.recv_buf.drain(..count)) {
                    *slot = byte;
                }
                result = Some(Ok(count));
                return true;
            }
            if t.fin_received || t.state == State::Closed {
                result = Some(match t.error.take() {
                    Some(error) => Err(error),
                    None => Ok(0),
                });
                return true;
            }
            false
        });
        if !satisfied {
            return Err(EINTR);
        }
        let result = result.ok_or(EINTR)?;
        if matches!(result, Ok(count) if count > 0) {
            // Pencere yeterince açıldıysa karşı tarafa güncelleme gönder
            let update = {
                let mut t = conn.tcb.lock();
                let window = t.recv_window();
                if window > 0 && (t.advertised == 0 || window >= t.advertised + MSS as u32) {
                    t.ack_pending = true;
                    true
                } else {
                    false
                }
            };
            if update {
                let _ = conn.flush();
            }
        }
        result
    }

    fn write(&self, data: &[u8]) -> Result<usize, Errno> {
        let conn = self.conn()?;
        let mut written = 0;
        while written < data.len() {
            let mut chunk = 0;
            let mut failure = None;
            let satisfied = conn.waiters.wait_until(|| {
                let mut t = conn.tcb.lock();
                if !matches!(t.state, State::Established | State::CloseWait) || t.fin_queued {
                    failure = Some(t.error.unwrap_or(EPIPE));
                    return true;
                }
                let space = SEND_CAP - t.send_buf.len();
                if space == 0 {
                    return false;
                }
                chunk = space.min(data.len() - written);
                t.send_buf.extend(&data[written..written + chunk]);
                true
            });
            if !satisfied {
                return if written > 0 { Ok(written) } else { Err(EINTR) };
            }
            if let Some(error) = failure {
                return if written > 0 { Ok(written) } else { Err(error) };
            }
            written += chunk;
            let _ = conn.flush();
        }
        Ok(written)
    }

    fn bind(&self, port: u16) -> Result<(), Errno> {
        if !matches!(*self.sock.lock(), Sock::Fresh) {
            return Err(EINVAL);
        }
        let port = if port == 0 { pick_ephemeral_port()? } else { port };
        *self.sock.lock() = Sock::Bound(port);
        Ok(())
    }

    fn listen(&self, backlog: usize) -> Result<(), Errno> {
        let port = match &*self.sock.lock() {
            Sock::Bound(port) => *port,
            Sock::Fresh => 0,
            Sock::Listening(_) => return Ok(()),
            Sock::Connected(_) => return Err(EISCONN),
        };
        let port = if port == 0 { pick_ephemeral_port()? } else { port };
        let listener = Arc::new(Listener {
            port,
            backlog: backlog.clamp(1, MAX_BACKLOG),
            queue: SpinLock::new(VecDeque::new()),
            waiters: WaitQueue::new(),
            closed: AtomicBool::new(false),
        });
        {
            let mut listeners = LISTENERS.lock();
            if listeners.iter().any(|other| other.port == port && !other.closed.load(Ordering::Acquire)) {
                return Err(EADDRINUSE);
            }
            listeners.push(listener.clone());
        }
        *self.sock.lock() = Sock::Listening(listener);
        Ok(())
    }

    fn accept(&self) -> Result<(alloc::sync::Arc<dyn Handle>, [u8; 4], u16), Errno> {
        let listener = match &*self.sock.lock() {
            Sock::Listening(listener) => listener.clone(),
            _ => return Err(EINVAL),
        };
        let mut accepted = None;
        let satisfied = listener.waiters.wait_until(|| {
            accepted = listener.queue.lock().pop_front();
            accepted.is_some()
        });
        let conn = accepted.filter(|_| satisfied).ok_or(EINTR)?;
        let (ip, port) = (conn.remote_ip, conn.remote_port);
        Ok((Arc::new(TcpSocket::from_conn(conn)), ip, port))
    }

    fn connect(&self, ip: [u8; 4], port: u16) -> Result<(), Errno> {
        let local = match &*self.sock.lock() {
            Sock::Fresh => 0,
            Sock::Bound(port) => *port,
            _ => return Err(EISCONN),
        };
        let local = if local == 0 { pick_ephemeral_port()? } else { local };
        let conn = Conn::new(local, ip, port, None, Tcb::new(State::SynSent, new_iss()));
        {
            let mut conns = CONNS.lock();
            if conns.iter().any(|other| other.local_port == local && other.remote_ip == ip && other.remote_port == port) {
                return Err(EADDRINUSE);
            }
            conns.push(conn.clone());
        }
        *self.sock.lock() = Sock::Connected(conn.clone());
        let fail = |error: Errno| {
            conn.tcb.lock().state = State::Closed;
            remove_conn(&conn);
            *self.sock.lock() = Sock::Fresh;
            error
        };
        if let Err(error) = conn.flush() {
            return Err(fail(error)); // ARP çözülemedi: ağ ulaşılamaz
        }
        let satisfied = conn.waiters.wait_until(|| !matches!(conn.tcb.lock().state, State::SynSent | State::SynReceived));
        if !satisfied {
            return Err(EINTR); // bağlantı arka planda sürer
        }
        let mut t = conn.tcb.lock();
        if t.state == State::Closed {
            let error = t.error.take().unwrap_or(ECONNREFUSED);
            drop(t);
            return Err(fail(error));
        }
        Ok(())
    }

    fn shutdown(&self, how: u32) -> Result<(), Errno> {
        let conn = self.conn()?;
        if how >= 1 {
            {
                let mut t = conn.tcb.lock();
                if matches!(t.state, State::Established | State::CloseWait) {
                    t.fin_queued = true;
                }
            }
            let _ = conn.flush();
        }
        Ok(())
    }

    fn send_to(&self, _ip: [u8; 4], _port: u16, data: &[u8]) -> Result<usize, Errno> {
        self.write(data) // bağlı soketlerde adres yok sayılır
    }

    fn recv_from(&self, buffer: &mut [u8]) -> Result<(usize, [u8; 4], u16), Errno> {
        let conn = self.conn()?;
        let count = self.read(buffer)?;
        Ok((count, conn.remote_ip, conn.remote_port))
    }
}
