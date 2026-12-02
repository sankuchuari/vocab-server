mod test;
mod protocol;
use crate::test::{protocol_test,get_json_test};

fn main() -> std::io::Result<()> {
    protocol_test().expect("protocol test wrong");
    get_json_test("image1.jpg")?;
    Ok(())
}