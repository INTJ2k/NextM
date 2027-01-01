//! sixm's egui interface on PengVIn's HUD: PengVIn calls [`paint`] once a
//! composited frame, and `sixm_egui::host` draws what egui last submitted
//! with its canvases, clip rectangles and meshes.

use pengvin_mod::overlay::{MeshVertex, Overlay};
use sixm_egui::host::{Target, Vertex};

const _: () = assert!(size_of::<Vertex>() == size_of::<MeshVertex>() && align_of::<Vertex>() == align_of::<MeshVertex>());

struct Hud<'a> {
    o: &'a Overlay,
    /// A clip rectangle of ours is pushed.
    clipped: bool,
}

impl Target for Hud<'_> {
    fn create(&mut self, width: u32, height: u32) -> Option<u32> {
        // SAFETY: PengVIn's table, alive for this call.
        let id = unsafe { (self.o.canvas_create)(self.o.ctx, width, height) };
        (id != 0).then_some(id)
    }

    fn update(&mut self, canvas: u32, x: u32, y: u32, width: u32, height: u32, rgba: &[u8]) -> bool {
        // SAFETY: `rgba` holds `height` rows of `width * 4` bytes, borrowed for the call.
        unsafe { (self.o.canvas_update_rect)(self.o.ctx, canvas, x, y, width, height, rgba.as_ptr(), rgba.len(), width * 4) != 0 }
    }

    fn destroy(&mut self, canvas: u32) {
        // SAFETY: as above.
        unsafe { (self.o.canvas_destroy)(self.o.ctx, canvas) }
    }

    fn clip(&mut self, rect: Option<[f32; 4]>) {
        if std::mem::take(&mut self.clipped) {
            // SAFETY: as above; pops only the rectangle pushed here.
            unsafe { (self.o.pop_clip)(self.o.ctx) }
        }
        if let Some([x, y, w, h]) = rect {
            // SAFETY: as above.
            unsafe { (self.o.push_clip)(self.o.ctx, x, y, w, h) };
            self.clipped = true;
        }
    }

    fn mesh(&mut self, canvas: u32, vertices: &[Vertex], indices: &[u32]) {
        // SAFETY: `Vertex` has `MeshVertex`'s layout (checked above); both
        // slices are borrowed for the call.
        unsafe {
            (self.o.draw_mesh)(self.o.ctx, canvas, vertices.as_ptr().cast(), vertices.len(), indices.as_ptr(), indices.len())
        }
    }
}

/// Our clip rectangle is popped however painting ends, a panic too, so what
/// is drawn after us is not cut by it.
impl Drop for Hud<'_> {
    fn drop(&mut self) {
        self.clip(None);
    }
}

pub(super) fn paint(o: &Overlay) {
    if (o.size as usize) < size_of::<Overlay>() || o.width < 1.0 || o.height < 1.0 {
        return;
    }
    let mut hud = Hud { o, clipped: false };
    sixm_egui::host::paint((o.width as u32, o.height as u32), &mut hud);
}
