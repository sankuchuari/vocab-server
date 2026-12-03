use std::io::{Error, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;
use crate::protocol::{
    decode_payload, encode_frame, CmdType, HEADER_SIZE, MAGIC, MAX_PAYLOAD_SIZE, PROTOCOL_VERSION,
};

fn handle_client(mut stream: TcpStream) -> std::io::Result<()> {
    let peer_addr = stream.peer_addr()?;
    println!("[{}] 客户端已建立长连接", peer_addr);

    // 可选：设置 60 秒读超时，防止僵尸连接永久占用线程（客户端可用心跳包保活）
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;

    loop {
        // 1. 读取 8 字节协议头
        let mut head = [0u8; HEADER_SIZE];
        match stream.read_exact(&mut head) {
            Ok(_) => {}
            // 关键：如果在读取新帧的第一个字节前遇到 UnexpectedEof，说明客户端正常关闭了连接
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => {
                println!("[{}] 客户端正常断开连接", peer_addr);
                return Ok(());
            }
            // 其他错误（如超时 WouldBlock/TimedOut、连接重置等）直接向上抛出并断开
            Err(e) => return Err(e),
        }

        let magic = &head[0..2];
        let version = head[2];
        let command = head[3];
        let len_buf: [u8; 4] = head[4..8].try_into().unwrap();

        // 2. 严格校验协议头（一旦出错必须立即 return 断开连接，防止残留字节污染后续帧）
        if magic != MAGIC {
            return Err(Error::new(ErrorKind::InvalidData, "invalid magic"));
        }
        if version != PROTOCOL_VERSION {
            return Err(Error::new(ErrorKind::InvalidData, "unsupported protocol version"));
        }

        let data_len = u32::from_be_bytes(len_buf);
        if data_len > MAX_PAYLOAD_SIZE {
            return Err(Error::new(ErrorKind::InvalidData, "payload exceeds max size"));
        }

        // 3. 读取变长负载数据
        let mut data_buf = vec![0u8; data_len as usize];
        stream.read_exact(&mut data_buf)?;

        // 4. 根据 CmdType 分发业务逻辑
        match command {
            x if x == CmdType::Test as u8 => {
                let received_vec: Vec<i32> = decode_payload(&data_buf)
                    .map_err(|e| Error::new(ErrorKind::InvalidData, format!("反序列化失败: {}", e)))?;
                println!("[{}] 收到 Test 数据: {:?}", peer_addr, received_vec);

                // 服务端回发响应帧（例如将数组元素翻倍后返回）
                let reply: Vec<i32> = received_vec.into_iter().map(|v| v * 2).collect();
                let resp_frame = encode_frame(CmdType::Test, &reply)
                    .map_err(|e| Error::new(ErrorKind::Other, e))?;
                stream.write_all(&resp_frame)?;
                stream.flush()?;
            }
            _ => {
                println!("[{}] 收到未知指令: 0x{:02X}", peer_addr, command);
                let err_frame = encode_frame(CmdType::ErrorResponse, &"Unsupported command")
                    .map_err(|e| Error::new(ErrorKind::Other, e))?;
                stream.write_all(&err_frame)?;
                stream.flush()?;
            }
        }
    }
}

pub(crate) fn protocol_test() -> std::io::Result<()> {
    let listener = TcpListener::bind("0.0.0.0:9000")?;
    println!("长连接服务端已启动，监听 0.0.0.0:9000...");

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                // 为每个长连接分配独立线程，避免阻塞其他客户端接入
                thread::spawn(move || {
                    if let Err(e) = handle_client(stream) {
                        eprintln!("连接异常终止: {}", e);
                    }
                });
            }
            Err(e) => eprintln!("接受连接失败: {}", e),
        }
    }
    Ok(())
}

use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct ParsedVocabItem {
    pub word: String,
    pub entries: Vec<(Option<String>, String)>,
}

#[derive(Debug, Clone)]
struct OcrBox {
    text: String,
    x_min: f32,
    x_max: f32,
    y_center: f32,
    height: f32,
}

fn collect_ocr_boxes(val: &Value, out: &mut Vec<OcrBox>) {
    match val {
        Value::Array(arr) => {
            for item in arr {
                collect_ocr_boxes(item, out);
            }
        }
        Value::Object(map) => {
            // 1. 兼容 PaddleOCR 常见的并行数组结构：{ "rec_texts": [...], "dt_polys": [...] }
            if let (Some(Value::Array(texts)), Some(Value::Array(polys))) = (
                map.get("rec_texts").or_else(|| map.get("texts")),
                map.get("dt_polys")
                    .or_else(|| map.get("rec_boxes"))
                    .or_else(|| map.get("boxes")),
            ) {
                for (t, p) in texts.iter().zip(polys.iter()) {
                    if let (Some(s), Some((x_min, x_max, y_min, y_max))) =
                        (t.as_str(), parse_box_bounds(p))
                    {
                        let trimmed = s.trim();
                        if !trimmed.is_empty() {
                            out.push(OcrBox {
                                text: trimmed.to_string(),
                                x_min,
                                x_max,
                                y_center: (y_min + y_max) * 0.5,
                                height: (y_max - y_min).max(1.0),
                            });
                        }
                    }
                }
                return;
            }

            // 2. 兼容单条对象结构：遍历所有字段，自动匹配任意名字的文本字段和任意名字的坐标字段
            let mut found_text: Option<String> = None;
            let mut found_bounds: Option<(f32, f32, f32, f32)> = None;

            for v in map.values() {
                if found_text.is_none() {
                    if let Some(s) = v.as_str() {
                        let trimmed = s.trim();
                        if !trimmed.is_empty() {
                            found_text = Some(trimmed.to_string());
                        }
                    }
                }
                if found_bounds.is_none() {
                    if let Some(bounds) = parse_box_bounds(v) {
                        found_bounds = Some(bounds);
                    }
                }
            }

            if let (Some(text), Some((x_min, x_max, y_min, y_max))) = (found_text, found_bounds) {
                out.push(OcrBox {
                    text,
                    x_min,
                    x_max,
                    y_center: (y_min + y_max) * 0.5,
                    height: (y_max - y_min).max(1.0),
                });
                return;
            }

            // 3. 继续递归子对象
            for v in map.values() {
                collect_ocr_boxes(v, out);
            }
        }
        _ => {}
    }
}

fn parse_box_bounds(v: &Value) -> Option<(f32, f32, f32, f32)> {
    let arr = v.as_array()?;
    if arr.len() == 4 && arr[0].is_number() {
        // [x1, y1, x2, y2] 格式
        let x1 = arr[0].as_f64()? as f32;
        let y1 = arr[1].as_f64()? as f32;
        let x2 = arr[2].as_f64()? as f32;
        let y2 = arr[3].as_f64()? as f32;
        return Some((x1.min(x2), x1.max(x2), y1.min(y2), y1.max(y2)));
    }

    // [[x0, y0], [x1, y1], ...] 四点或多点多边形格式
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for pt in arr {
        if let Some(pair) = pt.as_array() {
            if pair.len() >= 2 {
                if let (Some(x), Some(y)) = (pair[0].as_f64(), pair[1].as_f64()) {
                    xs.push(x as f32);
                    ys.push(y as f32);
                }
            }
        }
    }
    if xs.is_empty() {
        return None;
    }
    let x_min = xs.iter().copied().fold(f32::INFINITY, f32::min);
    let x_max = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let y_min = ys.iter().copied().fold(f32::INFINITY, f32::min);
    let y_max = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    Some((x_min, x_max, y_min, y_max))
}

fn clean_meaning(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    loop {
        let trimmed = s
            .trim_end_matches(|c: char| {
                matches!(
                    c,
                    'V' | 'v' | '√' | '✔' | '✓' | '·' | '•' | '・' | '、' | '.' | ',' | ' '
                )
            })
            .to_string();
        if trimmed.len() == s.len() {
            break;
        }
        s = trimmed;
    }
    s
}

fn clean_word(raw: &str) -> String {
    raw.trim_end_matches(|c: char| matches!(c, '/' | '\\' | '.' | '、' | ' '))
        .trim()
        .to_string()
}

fn sort_and_merge_boxes(mut boxes: Vec<OcrBox>) -> Vec<String> {
    static CN_RE: OnceLock<Regex> = OnceLock::new();
    let cn_re = CN_RE.get_or_init(|| Regex::new(r"[\u{4e00}-\u{9fa5}]").unwrap());

    // 1. 按垂直 y_center 从上到下排序
    boxes.sort_by(|a, b| {
        let tol = a.height.min(b.height) * 0.5;
        if (a.y_center - b.y_center).abs() <= tol {
            a.x_min.total_cmp(&b.x_min)
        } else {
            a.y_center.total_cmp(&b.y_center)
        }
    });

    // 2. 分离“主词条框（含英文字母）”和“纯中文续行框（不含英文字母且含汉字）”
    let mut main_boxes: Vec<OcrBox> = Vec::new();
    let mut cont_boxes: Vec<OcrBox> = Vec::new();

    for b in boxes {
        let has_ascii = b.text.chars().any(|c| c.is_ascii_alphabetic());
        let has_cn = cn_re.is_match(&b.text);
        if has_ascii {
            main_boxes.push(b);
        } else if has_cn && b.text.chars().count() <= 20 {
            cont_boxes.push(b);
        }
    }

    // 3. 每个纯中文续行框，抬头寻找在它上方（y_center 更小）且垂直距离最近的 main_box
    for cont in cont_boxes {
        let mut best_idx: Option<usize> = None;
        let mut min_dy = f32::INFINITY;

        for (idx, main) in main_boxes.iter().enumerate() {
            let dy = cont.y_center - main.y_center;
            // 必须在 main_box 下方（dy > 0），且垂直距离不超过 2.5 倍行高，水平方向有交集
            let x_overlap = cont.x_min < main.x_max && cont.x_max > main.x_min;
            if dy > 0.0 && dy < main.height * 2.5 && x_overlap && dy < min_dy {
                min_dy = dy;
                best_idx = Some(idx);
            }
        }

        if let Some(idx) = best_idx {
            main_boxes[idx].text = format!(
                "{}{}",
                clean_meaning(&main_boxes[idx].text),
                cont.text.trim()
            );
            // 更新该主框的底部 y_center，支持连续两行纯中文续行（如 "最初；在刚" -> "开始的时候"）
            main_boxes[idx].y_center = cont.y_center;
        }
    }

    main_boxes.into_iter().map(|b| b.text).collect()
}


fn parse_ocr_line(raw_line: &str) -> Option<ParsedVocabItem> {
    static PHONETIC_RE: OnceLock<Regex> = OnceLock::new();
    static POS_RE: OnceLock<Regex> = OnceLock::new();
    static CN_RE: OnceLock<Regex> = OnceLock::new();

    let phonetic_re = PHONETIC_RE.get_or_init(|| Regex::new(r"[/\[][^/\]]{1,40}[/\]]").unwrap());
    let pos_re = POS_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[\s/])(vt|vi|adj|adv|prep|conj|pron|num|art|phr|aux|n|v)[\.、]\s*")
            .unwrap()
    });
    let cn_re = CN_RE.get_or_init(|| Regex::new(r"[\u{4e00}-\u{9fa5}]").unwrap());

    let cleaned = raw_line.replace(['✔', '✓', '√', '•', '·', '・'], " ");
    let no_phonetic = phonetic_re.replace_all(&cleaned, " ");
    let compact: String = no_phonetic.split_whitespace().collect::<Vec<_>>().join(" ");

    let has_ascii_alpha = compact.chars().any(|c| c.is_ascii_alphabetic());
    let cn_match = cn_re.find(&compact)?;
    if !has_ascii_alpha {
        return None;
    }

    let pos_matches: Vec<_> = pos_re.find_iter(&compact).collect();
    if !pos_matches.is_empty() {
        let word = clean_word(&compact[..pos_matches[0].start()]);
        if word.is_empty() || word.split_whitespace().count() > 6 {
            return None;
        }

        let mut entries = Vec::with_capacity(pos_matches.len());
        for i in 0..pos_matches.len() {
            let raw_pos = pos_matches[i].as_str().trim().trim_start_matches('/');
            let pos_core = raw_pos
                .trim_end_matches(|c: char| c == '.' || c == '、')
                .to_lowercase();
            let pos_str = format!("{}.", pos_core);

            let start = pos_matches[i].end();
            let end = if i + 1 < pos_matches.len() {
                pos_matches[i + 1].start()
            } else {
                compact.len()
            };
            let meaning = clean_meaning(&compact[start..end]);
            if !meaning.is_empty() {
                entries.push((Some(pos_str), meaning));
            }
        }

        if entries.is_empty() {
            return None;
        }
        return Some(ParsedVocabItem { word, entries });
    }

    let word = clean_word(&compact[..cn_match.start()]);
    let meaning = clean_meaning(&compact[cn_match.start()..]);
    if word.is_empty() || meaning.is_empty() || word.split_whitespace().count() > 6 {
        return None;
    }

    Some(ParsedVocabItem {
        word,
        entries: vec![(None, meaning)],
    })
}

pub(crate) fn get_json_test(img_path: &str) -> std::io::Result<()> {
    vocab_imageprep::warmup().expect("模型预热失败");

    let json = vocab_imageprep::process_image_to_json(img_path)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;

    let root: Value = serde_json::from_str(&json)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    // 1. 提取带几何坐标的文本框，按空间位置排序并合并断行
    let mut boxes = Vec::new();
    collect_ocr_boxes(&root, &mut boxes);
    let lines = sort_and_merge_boxes(boxes);

    // 2. 过滤提取单词 + 词性 + 中文
    let vocab_list: Vec<ParsedVocabItem> = lines
        .iter()
        .filter_map(|line| parse_ocr_line(line))
        .collect();

    // 3. 逐个打印结果
    if vocab_list.is_empty() {
        println!("该页面没有单词列表");
    } else {
        println!("\n=== 提取到的单词列表（共 {} 个）===", vocab_list.len());
        for (idx, item) in vocab_list.iter().enumerate() {
            let meanings_str: Vec<String> = item
                .entries
                .iter()
                .map(|(pos, cn)| match pos {
                    Some(p) => format!("{} {}", p, cn),
                    None => cn.clone(),
                })
                .collect();
            println!("{}. {} -> {}", idx + 1, item.word, meanings_str.join(" | "));
        }
    }

    Ok(())
}