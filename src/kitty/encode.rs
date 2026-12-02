use base64::{Engine as _, engine::general_purpose::STANDARD};

/// Maximum base64 payload carried by one Kitty graphics APC chunk.
pub const MAX_CHUNK: usize = 4096;

/// A source rectangle in image pixels, used to crop partially visible graphics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Encode PNG bytes as one or more `a=t` transmit commands.
///
/// Kitty requires the payload to be split into chunks of at most 4096 base64
/// bytes. The first chunk carries the action and image ID; every chunk except
/// the last sets `m=1`.
#[must_use]
pub fn transmit_png(image_id: u32, png: &[u8]) -> Vec<String> {
    if png.is_empty() {
        return Vec::new();
    }

    let encoded = STANDARD.encode(png);
    let chunks: Vec<&[u8]> = encoded.as_bytes().chunks(MAX_CHUNK).collect();
    let last = chunks.len().saturating_sub(1);
    let mut commands = Vec::with_capacity(chunks.len());

    for (index, chunk) in chunks.iter().enumerate() {
        let more = u8::from(index != last);
        let payload = String::from_utf8_lossy(chunk);
        if index == 0 {
            commands.push(format!(
                "\x1b_Ga=t,f=100,i={image_id},q=2,m={more};{payload}\x1b\\"
            ));
        } else {
            commands.push(format!("\x1b_Gm={more};{payload}\x1b\\"));
        }
    }

    commands
}

/// Place an already transmitted image at the current cursor position.
///
/// `columns` and `rows` are sized in terminal cells. `source` crops the image in
/// pixels, which is how partial scroll visibility is handled without
/// retransmitting the image.
#[must_use]
pub fn place(
    image_id: u32,
    placement_id: u32,
    columns: u16,
    rows: u16,
    source: Option<SourceRect>,
    z: i32,
) -> String {
    let mut control =
        format!("a=p,i={image_id},p={placement_id},c={columns},r={rows},z={z},C=1,q=2");
    if let Some(rect) = source {
        control.push_str(&format!(
            ",x={},y={},w={},h={}",
            rect.x, rect.y, rect.width, rect.height
        ));
    }
    format!("\x1b_G{control}\x1b\\")
}

/// Delete one placement while keeping the transmitted image cached.
#[must_use]
pub fn delete_placement(image_id: u32, placement_id: u32) -> String {
    format!("\x1b_Ga=d,d=i,i={image_id},p={placement_id},q=2\x1b\\")
}

/// Delete one image and all of its placements.
#[must_use]
pub fn delete_image(image_id: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={image_id},q=2\x1b\\")
}

/// Delete every placement and image owned by this terminal session.
#[must_use]
pub fn delete_all() -> String {
    "\x1b_Ga=d,d=A,q=2\x1b\\".to_string()
}

/// Build the canonical KGP support query followed by primary device attributes.
#[must_use]
pub fn support_query() -> String {
    "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c".to_string()
}

/// Return true when an OK graphics reply arrives before the DA1 reply.
#[must_use]
pub fn parse_support_reply(reply: &str) -> bool {
    let graphics = reply.find("\x1b_G");
    let device_attributes = reply.find("\x1b[?");
    match (graphics, device_attributes) {
        (Some(graphics), Some(da1)) => graphics < da1,
        (Some(_), None) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_CHUNK, SourceRect, delete_all, delete_image, delete_placement, parse_support_reply,
        place, support_query, transmit_png,
    };

    #[test]
    fn transmits_small_png_in_one_chunk() {
        let commands = transmit_png(7, b"png");
        assert_eq!(commands.len(), 1);
        assert!(commands[0].starts_with("\x1b_Ga=t,f=100,i=7,q=2,m=0;"));
        assert!(commands[0].ends_with("\x1b\\"));
    }

    #[test]
    fn chunking_splits_large_payloads_at_4096_bytes() {
        let png = vec![0_u8; 9000];
        let commands = transmit_png(9, &png);
        assert!(commands.len() >= 3);
        assert!(commands[0].contains("a=t,f=100,i=9"));
        assert!(commands[0].contains("m=1;"));
        assert!(commands[0].len() < MAX_CHUNK + 128);
        assert!(
            commands
                .last()
                .is_some_and(|command| command.contains("m=0;"))
        );
    }

    #[test]
    fn places_with_crop_and_delete_commands() {
        let placed = place(
            5,
            6,
            40,
            12,
            Some(SourceRect {
                x: 0,
                y: 17,
                width: 320,
                height: 204,
            }),
            -1,
        );
        assert!(placed.contains("a=p,i=5,p=6,c=40,r=12,z=-1,C=1,q=2"));
        assert!(placed.contains(",x=0,y=17,w=320,h=204"));
        assert_eq!(delete_placement(5, 6), "\x1b_Ga=d,d=i,i=5,p=6,q=2\x1b\\");
        assert_eq!(delete_image(5), "\x1b_Ga=d,d=I,i=5,q=2\x1b\\");
        assert_eq!(delete_all(), "\x1b_Ga=d,d=A,q=2\x1b\\");
    }

    #[test]
    fn support_reply_requires_graphics_before_da1() {
        assert!(support_query().ends_with("\x1b[c"));
        assert!(parse_support_reply("\x1b_Gi=31;OK\x1b\\\x1b[?1;2c"));
        assert!(!parse_support_reply("\x1b[?1;2c\x1b_Gi=31;OK\x1b\\"));
        assert!(!parse_support_reply("\x1b[?1;2c"));
    }
}
