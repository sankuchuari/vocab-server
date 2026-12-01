mod test;
mod protocol;

use crate::test::protocol_test;

fn main() -> std::io::Result<()> {
    protocol_test().expect("protocol test wrong");
    Ok(())
}