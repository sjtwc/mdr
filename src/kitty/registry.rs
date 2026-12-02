use std::collections::HashSet;

use super::encode;

/// Tracks transmitted images and visible placements for one reader session.
#[derive(Debug, Default)]
pub struct Registry {
    transmitted: HashSet<u32>,
    visible: HashSet<(u32, u32)>,
    pending: HashSet<(u32, u32)>,
}

impl Registry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Transmit an image once. Returns an empty list when it is already cached.
    pub fn transmit(&mut self, image_id: u32, png: &[u8]) -> Vec<String> {
        if !self.transmitted.insert(image_id) {
            return Vec::new();
        }
        encode::transmit_png(image_id, png)
    }

    /// Record a placement drawn in the current frame.
    pub fn mark_visible(&mut self, image_id: u32, placement_id: u32) {
        self.pending.insert((image_id, placement_id));
    }

    /// Delete placements that were visible last frame but not this one.
    pub fn finish_frame(&mut self) -> Vec<String> {
        let stale: Vec<(u32, u32)> = self.visible.difference(&self.pending).copied().collect();
        self.visible = std::mem::take(&mut self.pending);
        stale
            .into_iter()
            .map(|(image_id, placement_id)| encode::delete_placement(image_id, placement_id))
            .collect()
    }

    /// Forget session state and emit a delete-all command.
    #[must_use]
    pub fn cleanup(&mut self) -> String {
        self.transmitted.clear();
        self.visible.clear();
        self.pending.clear();
        encode::delete_all()
    }
}

#[cfg(test)]
mod tests {
    use super::Registry;

    #[test]
    fn transmits_each_image_once() {
        let mut registry = Registry::new();
        assert_eq!(registry.transmit(1, b"png").len(), 1);
        assert!(registry.transmit(1, b"png").is_empty());
    }

    #[test]
    fn finish_frame_deletes_offscreen_placements() {
        let mut registry = Registry::new();
        registry.mark_visible(1, 1);
        assert!(registry.finish_frame().is_empty());

        assert_eq!(registry.finish_frame().len(), 1);
        assert!(registry.cleanup().contains("d=A"));
    }
}
