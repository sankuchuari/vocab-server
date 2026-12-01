
// 0               1               2               3               4
// +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
// |         Magic (2B)            |  Version (1B) |  CmdType (1B) |  <-- 前 4 字节
// +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
// |                        PayloadLen (4B)                        |  <-- 后 4 字节
// +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
// |                                                               |
// |                   PostcardBytes (N 字节)                      |  <-- 业务负载
// |                                                               |
// +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+

use serde::{de::DeserializeOwned, Serialize};

pub const MAGIC: [u8; 2] = *b"VB";
pub const PROTOCOL_VERSION: u8 = 1;
pub const HEADER_SIZE: usize = 8;
pub const MAX_PAYLOAD_SIZE: u32 = 16 * 1024 * 1024; // 上限 16MB（兼容上传压缩照片）

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmdType {
    Test = 0x1A,
    GetServerInfo     = 0x00, // 无鉴权：拉取服务器名与隐私协议
    Auth              = 0x01, // 注册 / 登录（附带 agreed_policy_hash）
    ListBooks         = 0x02, // 拉取词书目录
    UploadBook        = 0x03, // 上传 / 合并词书（私有或公共）
    FetchQuiz         = 0x04, // 拉取随机打乱的背诵题目
    SubmitQuiz        = 0x05, // 提交背诵答案（触发三级容错判题）
    ExportBook        = 0x06, // 下载单本词书 (.vbook 字节流)
    ImportBook        = 0x07, // 导入单本词书 (.vbook 字节流)
    FetchAuditTasks   = 0x08, // 拉取管理员审核工单（排除上传者本人）
    SubmitAuditResult = 0x09, // 提交管理员裁决
    UploadImageOcr    = 0x0A, // 上传压缩图片给服务端识词
    FetchCampaign     = 0x0B, // 拉取当前有效活动与 UI 排版树
    CampaignAction    = 0x0C, // 触发活动按钮动作（兑换/打卡领取）
    ErrorResponse     = 0xFF, // 统一错误返回
}

/// 编码一帧完整二进制数据包
pub fn encode_frame<T: Serialize + ?Sized>(cmd: CmdType, payload: &T) -> Result<Vec<u8>, postcard::Error> {
    let body = postcard::to_allocvec(payload)?;
    let len = body.len() as u32;
    let mut frame = Vec::with_capacity(HEADER_SIZE + body.len());
    frame.extend_from_slice(&MAGIC);
    frame.push(PROTOCOL_VERSION);
    frame.push(cmd as u8);
    frame.extend_from_slice(&len.to_be_bytes());
    frame.extend_from_slice(&body);
    Ok(frame)
}

/// 解码负载数据
pub fn decode_payload<T: DeserializeOwned>(body: &[u8]) -> Result<T, postcard::Error> {
    postcard::from_bytes(body)
}
