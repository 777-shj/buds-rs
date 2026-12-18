//! RCSP 协议编解码 —— 全部常量来自 2026-11-20 在 Redmi Buds 6 青春版上的实测。
//!
//! 帧格式：`fe dc ba c4 | op | len(2,BE) | counter | payload | ef`
//! ⚠️ `len` 只算 **counter(1) + payload**，多写 1 字节会让所有 config id 错位。

pub const FLAG_COMMAND: u8 = 0xC4;
pub const FLAG_RESPONSE: u8 = 0x04;
pub const FLAG_NOTIFY: u8 = 0xC7;
pub const FRAME_HEADER: [u8; 4] = [0xFE, 0xDC, 0xBA, FLAG_COMMAND];
pub const FRAME_TAIL: u8 = 0xEF;

/// 电量所在的 CommonConfig id（实测恒返 `07 07` = 左右耳各 7%）。
pub const CONFIG_BATTERY: u16 = 0x0A;
/// 降噪状态所在 config id。
pub const CONFIG_NOISE: u16 = 0x0B;

pub const OP_CONFIG_READ: u8 = 0xF3;
pub const OP_CONFIG_WRITE: u8 = 0xF2;
pub const OP_SET_NOISE: u8 = 0x08;
pub const OP_IDENTITY: u8 = 0x02;

/// 降噪模式（实测三档全部可切并读回确认）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseMode {
    Off = 0,
    Anc = 1,
    Transparency = 2,
}

impl NoiseMode {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Off),
            1 => Some(Self::Anc),
            2 => Some(Self::Transparency),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "关闭",
            Self::Anc => "降噪",
            Self::Transparency => "通透",
        }
    }
}

/// 电量读数（每个字节一个数值；最高位 = 充电中，0xFF = 未知）。
///
/// ⚠️ **来源**：权威来源是身份响应 op 0x02 的 attr 0x07（MULT_BATTERY）TLV：
/// 实测 `e4 e4 40` → 左耳 100% 充电中 / 右耳 100% 充电中 / 充电盒 64%。
/// （XiaoAi SPP 文档：MULT_BATTERY 第 0 字节左耳、第 1 字节右耳、第 2 字节充电盒，
///  最高位为充电标志，取不到时填 0xFF。）
///
/// CommonConfig 10 里那两个字节 `07 07` **不能**当电量百分比用 —— 它长时间恒为
/// 0707（>1 小时），且与身份响应里真实电量（e4 e4 40）完全矛盾，语义未明。
/// 曾把它误当电量并显示成「7%」——保留 `from_config` 仅供对照，UI 不再使用。
#[derive(Debug, Clone, Copy, Default)]
pub struct Battery {
    /// 左耳百分比；None 表示未知（0xFF）。
    pub left: Option<u8>,
    pub right: Option<u8>,
    /// 充电盒百分比；None 表示该型号不上报或未知。
    pub case: Option<u8>,
    /// 左耳是否充电中（原始字节最高位）。
    pub left_charging: bool,
    pub right_charging: bool,
    pub case_charging: bool,
}

impl Battery {
    fn byte_to_pct(raw: u8) -> Option<u8> {
        if raw == 0xFF {
            None
        } else if raw >= 0x80 {
            Some(raw - 0x80) // 高位置 1 表示充电中
        } else {
            Some(raw)
        }
    }

    fn is_charging(raw: u8) -> bool {
        raw != 0xFF && raw >= 0x80
    }

    fn from_one(raw: u8) -> (Option<u8>, bool) {
        (Self::byte_to_pct(raw), Self::is_charging(raw))
    }

    /// 从身份响应里解析电量：扫描 TLV 找 attr 0x07（MULT_BATTERY，3 字节）。
    ///
    /// payload = status(1) + counter(1) + TLV记录...；每条 TLV = `len(1) attr(1) data(len-1)`。
    /// 实测记录：`04 07 e4 e4 40`（len=4, attr=0x07, data=左/右/盒）。
    pub fn from_identity(payload: &[u8]) -> Option<Self> {
        if payload.len() < 4 {
            return None;
        }
        let body = &payload[2..];
        let mut i = 0;
        while i + 1 < body.len() {
            let len = body[i] as usize;
            if len == 0 || i + 1 + len > body.len() {
                break;
            }
            let attr = body[i + 1];
            let data = &body[i + 2..i + 1 + len];
            if attr == 0x07 && data.len() >= 2 {
                let (left, left_charging) = Self::from_one(data[0]);
                let (right, right_charging) = Self::from_one(data[1]);
                let (case, case_charging) = match data.get(2) {
                    Some(&raw) => Self::from_one(raw),
                    None => (None, false),
                };
                return Some(Self {
                    left,
                    right,
                    case,
                    left_charging,
                    right_charging,
                    case_charging,
                });
            }
            i += 1 + len;
        }
        None
    }

    /// ⚠️ 旧误用：把 CommonConfig 10 的两个字节当电量。**保留仅供对照，不要拿去显示**。
    pub fn from_config(data: &[u8]) -> Self {
        let (left, left_charging) = data.first().copied().map_or((None, false), Self::from_one);
        let (right, right_charging) = data.get(1).copied().map_or((None, false), Self::from_one);
        let (case, case_charging) = data.get(2).copied().map_or((None, false), Self::from_one);
        Self {
            left,
            right,
            case,
            left_charging,
            right_charging,
            case_charging,
        }
    }
}

/// 构造一帧 RCSP 命令。
pub fn frame(op: u8, counter: u8, payload: &[u8]) -> Vec<u8> {
    let len = 1 + payload.len(); // counter + payload
    let mut v = Vec::with_capacity(7 + payload.len());
    v.extend_from_slice(&FRAME_HEADER);
    v.push(op);
    v.extend_from_slice(&(len as u16).to_be_bytes());
    v.push(counter);
    v.extend_from_slice(payload);
    v.push(FRAME_TAIL);
    v
}

/// 读一个 CommonConfig：`op=F3`，payload = `cid(2,BE)`。
pub fn build_config_read(config_id: u16, counter: u8) -> Vec<u8> {
    frame(OP_CONFIG_READ, counter, &config_id.to_be_bytes())
}

/// 读电量（config 10）。
pub fn build_battery_read(counter: u8) -> Vec<u8> {
    build_config_read(CONFIG_BATTERY, counter)
}

/// 读降噪状态（config 11）。
pub fn build_noise_read(counter: u8) -> Vec<u8> {
    build_config_read(CONFIG_NOISE, counter)
}

/// 设置降噪模式：`op=08`，payload = `02 04 <mode>`。
pub fn build_noise_set(mode: NoiseMode, counter: u8) -> Vec<u8> {
    frame(OP_SET_NOISE, counter, &[0x02, 0x04, mode as u8])
}

/// 读设备身份（VID/PID/名称）。
pub fn build_identity_read(counter: u8) -> Vec<u8> {
    frame(OP_IDENTITY, counter, &[0xFF, 0xFF, 0xFF, 0xFF])
}

/// 一个已解析的 RCSP 包。
#[derive(Debug, Clone)]
pub struct Packet {
    pub flags: u8,
    pub op: u8,
    pub payload: Vec<u8>,
}

impl Packet {
    /// 只保留为兼容旧调用；新解析器不再有 flags 字段。
    pub fn is_command(&self) -> bool {
        false
    }
}

/// 流式解析器：跨 RFCOMM 分片重组 RCSP 包。
#[derive(Default)]
pub struct StreamParser {
    buf: Vec<u8>,
}

impl StreamParser {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn reset(&mut self) {
        self.buf.clear();
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<Packet> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();

        loop {
            // 找帧头 fe dc ba c4
            let hdr = find_header(&self.buf);
            eprintln!("[proto] buf={} 字节 找到头={:?}", self.buf.len(), hdr);
            let Some(start) = hdr else {
                // 保留末尾可能的半个帧头
                let keep = self.buf.len().saturating_sub(3);
                if keep > 0 {
                    self.buf.drain(..keep);
                }
                break;
            };
            if start > 0 {
                self.buf.drain(..start);
            }
            // 最小帧 = 头4 + flags1 + op1 + len2 + 1 字节 body = 9
            if self.buf.len() < 9 {
                break;
            }
            // 帧布局（2026-11-27 用真实抓包校准）：
            //   fe dc ba <flags> <op> <len(2,BE)> <body(len)> ef
            // flags: 0x04=响应  0xc4=命令  0xc7=通知(需ACK)
            // body  = status(1) + counter(1) + data...（len 含前两字节）
            // 偏移：buf[0..3]=fe dc ba, buf[3]=flags, buf[4]=op, buf[5..7]=len(BE)
            // 早期写成 buf[4]/buf[5]/buf[6..8] 整体偏 1 字节，读出 len=17408。
            let flags = self.buf[3];
            let op = self.buf[4];
            let len = u16::from_be_bytes([self.buf[5], self.buf[6]]) as usize;
            // ⚠️ `len` 覆盖 status+counter+data，且**末尾的 ef 就是第 len 个字节**，
            // 所以整帧长度 = 头4 + flags1 + op1 + len2 + len = 8 + len。
            // 早期写成 `8 + len + 1`，导致所有帧都多算 1 字节、尾部校验必然失败
            // （2026-11-27 用真实抓包逐字节校准）。
            let total = 8 + len;
            eprintln!("[proto] flags={:02x} op={:02x} len={} total={} buflen={}",
                      flags, op, len, total, self.buf.len());
            if self.buf.len() < total {
                eprintln!("[proto] 数据不足，等待更多");
                break;
            }
            if self.buf[total - 1] != FRAME_TAIL {
                self.buf.drain(..4);
                continue;
            }
            // data 从第 7 字节开始（不是第 8）：[7..7+len)
            // payload = status(1) + counter(1) + records...
            const BODY_START: usize = 7;
            let payload = self.buf[BODY_START..BODY_START + len].to_vec();
            out.push(Packet { flags, op, payload });
            self.buf.drain(..total);
        }
        out
    }
}

fn find_header(buf: &[u8]) -> Option<usize> {
    // 帧头是 fe dc ba 后跟 flags（不是固定 c4）：
    //   0x04 = 响应、0xc4 = 命令、0xc7 = 通知（高位置 1 表示需要对端 ACK）
    // 早期实现只认 c4，导致所有响应帧（flags=04）都被跳过。
    if buf.len() < 4 {
        return None;
    }
    const VALID_FLAGS: [u8; 6] = [0x04, 0xC4, 0xC7, 0x84, 0x87, 0x07];
    (0..=buf.len() - 4).find(|&i| {
        buf[i] == 0xFE
            && buf[i + 1] == 0xDC
            && buf[i + 2] == 0xBA
            && VALID_FLAGS.contains(&buf[i + 3])
    })
}

/// 从 config 响应里取出指定 config id 的数据。
///
/// 响应体格式：`status(1) counter(1) [len(1) cid(2,BE) data...]*`
/// 从 config 响应里取出指定 config id 的数据。
///
/// payload（不含末尾 ef）= `status(1) + counter(1) + 记录...`
/// 记录格式：`len(1) + cid(2,BE) + data(len-2)`
/// 实测样例：`00 92 04 00 0a 07 07`
///   status=00 counter=92, 然后 len=04 cid=0x000a data=0707
pub fn extract_config(payload: &[u8], config_id: u16) -> Option<Vec<u8>> {
    if payload.len() < 3 {
        return None;
    }
    let body = &payload[2..]; // 跳过 status + counter
    let mut pos = 0;
    while pos < body.len() {
        let len = body[pos] as usize;
        // len 至少要为 cid(2) 留出空间
        if len < 2 {
            break;
        }
        let end = pos + 1 + len;
        if end > body.len() {
            break;
        }
        let cid = u16::from_be_bytes([body[pos + 1], body[pos + 2]]);
        if cid == config_id {
            return Some(body[pos + 3..end].to_vec());
        }
        pos = end;
    }
    None
}

/// 解析降噪状态响应（config 11 的数据：`mode(1) level(1)`）。
pub fn parse_noise(data: &[u8]) -> Option<(NoiseMode, u8)> {
    let mode = NoiseMode::from_u8(*data.first()?)?;
    let level = data.get(1).copied().unwrap_or(0);
    Some((mode, level))
}

/// 解析身份响应，返回 (vid, pid, 名称)。
pub fn parse_identity(payload: &[u8]) -> Option<(u16, u16, String)> {
    // payload: status(1) counter(1) 17(1) len(1) name... 03 01 ... vid pid ...
    if payload.len() < 6 {
        return None;
    }
    let body = &payload[2..];
    // 第一个记录：0x17 + len + 名称
    let mut name = String::new();
    let mut vid = 0u16;
    let mut pid = 0u16;
    if body.first() == Some(&0x17) && body.len() >= 2 {
        let nlen = body[1] as usize;
        if body.len() >= 2 + nlen {
            name = String::from_utf8_lossy(&body[2..2 + nlen]).to_string();
        }
    }
    // 找 27 17 (vid) 和 pid：扫描 record 模式
    let mut i = 0;
    while i + 4 < body.len() {
        if body[i] == 0x50 && body[i + 1] == 0x03 {
            // 50 03 27 17 XX YY  =>  vid 0x2717, pid
            vid = u16::from_be_bytes([body[i + 2], body[i + 3]]);
            if i + 5 < body.len() {
                pid = u16::from_be_bytes([body[i + 4], body[i + 5]]);
            }
            break;
        }
        i += 1;
    }
    if vid == 0 {
        return None;
    }
    Some((vid, pid, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_frame_matches_capture() {
        let f = build_battery_read(0x91);
        assert_eq!(hex(&f), "fedcbac4f3000391000aef");
    }

    #[test]
    fn noise_set_frame_matches_capture() {
        let f = build_noise_set(NoiseMode::Anc, 0xB2);
        assert_eq!(hex(&f), "fedcbac4080004b2020401ef");
    }

    #[test]
    fn parse_captured_battery() {
        // ⚠️ 仅验证旧误解码不崩；config10 的 0707 不是真实电量（见 Battery 注释）。
        assert_eq!(Battery::from_config(&[0x07, 0x07]).left, Some(7));
    }

    #[test]
    fn identity_battery_is_authoritative() {
        // 2026-12-18 实测身份响应（完整 payload）。attr 0x07 = e4 e4 40。
        let payload = hex_decode(
            "009117005265646d692042756473203620e99d92e698a5e78988\
             0301105105032717508a0204000205000407e4e440020800020900020a01020b01\
             020d05020e00020f01",
        );
        let b = Battery::from_identity(&payload).expect("identity 里应有 attr 07");
        assert_eq!(b.left, Some(100));
        assert_eq!(b.right, Some(100));
        assert_eq!(b.case, Some(64));
        assert!(b.left_charging && b.right_charging);
        assert!(!b.case_charging);
    }

    #[test]
    fn identity_battery_unknown_is_none() {
        // 0xFF = 未知；0x55 = 85% 未充电
        let payload = [0x00, 0x91, 0x04, 0x07, 0xFF, 0x55, 0x1E];
        let b = Battery::from_identity(&payload).unwrap();
        assert_eq!(b.left, None);
        assert_eq!(b.right, Some(0x55));
        assert_eq!(b.case, Some(30));
    }

    #[test]
    fn parse_captured_noise() {
        // 实测：读 config 11 返回 02 00 => 通透
        assert_eq!(parse_noise(&[0x02, 0x00]).unwrap().0, NoiseMode::Transparency);
    }

    #[test]
    fn extract_from_real_reply() {
        // 实测响应：00 91 04 00 0a 07 07
        let payload = [0x00, 0x91, 0x04, 0x00, 0x0A, 0x07, 0x07];
        assert_eq!(extract_config(&payload, CONFIG_BATTERY).unwrap(), vec![0x07, 0x07]);
    }

    #[test]
    fn full_capture_feed_yields_all_packets() {
        // 2026-12-19 实机一次 recv 收到的 146 字节：
        // 身份响应(含电量 e4 e4 40) + config10(0707) + 通知 + config11(0200) + 两条通知。
        let raw = hex_decode(
            "fedcba04020044009017005265646d692042756473203620e99d92e698a5e78988\
             0301105105032717508a0204000205000407e4e440020800020900020a01020b01\
             020d05020e00020f01ef\
             fedcba04f30007009204000a0707ef\
             fedcbac7f40005ac03000c03ef\
             fedcba04f30007009304000b0200ef\
             fedcbac7f40005ad03000c03ef\
             fedcbac7f40006ae04000a0707ef",
        );
        assert_eq!(raw.len(), 146, "测试样本应为 146 字节");

        let mut parser = StreamParser::new();
        let pkts = parser.feed(&raw);
        assert_eq!(pkts.len(), 6, "应解析出 6 个包，实际 {}", pkts.len());

        assert_eq!(pkts[0].op, OP_IDENTITY);
        let b = Battery::from_identity(&pkts[0].payload).expect("包 0 应带电量");
        assert_eq!((b.left, b.right, b.case), (Some(100), Some(100), Some(64)));
        assert!(b.left_charging && b.right_charging && !b.case_charging);

        // 第 4 个包是 config 11 的读回：02 00 → 通透
        assert_eq!(pkts[3].op, OP_CONFIG_READ);
        let noise = extract_config(&pkts[3].payload, CONFIG_NOISE).expect("应含 config 11");
        assert_eq!(parse_noise(&noise).unwrap().0, NoiseMode::Transparency);
    }

    #[test]
    fn noise_set_roundtrip_read_reply() {
        // 切换后设备读回 config 11 = 01 00 → 降噪
        let payload = [0x00, 0x93, 0x04, 0x00, 0x0B, 0x01, 0x00];
        let data = extract_config(&payload, CONFIG_NOISE).unwrap();
        assert_eq!(data, vec![0x01, 0x00]);
        assert_eq!(parse_noise(&data).unwrap().0, NoiseMode::Anc);
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn hex_decode(s: &str) -> Vec<u8> {
        let clean: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        (0..clean.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&clean[i..i + 2], 16).unwrap())
            .collect()
    }
}
