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

pub(crate) fn get_json_test(img_path: &str) -> std::io::Result<()> {
    let json = vocab_imageprep::process_image_to_json(img_path)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
    println!("{}", json);
    Ok(())
}