//! Allocate a single Compose color plane. Only the reply can carry its backing fd.
use super::*;
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::sync::{LazyLock, Weak};

type FileKey = (u64, u64);
static SURFACES: LazyLock<Mutex<HashMap<FileKey, Weak<BrokerPlane>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

// A shared Buffer/Texture pair, including its numbered descriptor. An IOSurface ID or a
// guest-supplied tag cannot authenticate a mapping. Only a shared fd for these pages can.
pub(super) struct BrokerPlane {
    key: FileKey,
    pub(super) buffer: Buffer,
    texture: Texture,
    pitch: u64,
    _index: SurfaceIndex,
}

impl Drop for BrokerPlane {
    fn drop(&mut self) {
        SURFACES.lock().unwrap().remove(&self.key);
    }
}

// Drop after the texture handle. GPU work already submitted is covered by release_index.
struct SurfaceIndex(Option<(IndexClass, u32)>);

impl Drop for SurfaceIndex {
    fn drop(&mut self) {
        if let Some((class, index)) = self.0 {
            release_index(class, index);
        }
    }
}

impl BrokerPlane {
    pub(super) fn lookup(key: FileKey) -> Option<Arc<Self>> {
        SURFACES.lock().unwrap().get(&key).and_then(Weak::upgrade)
    }

    pub(super) fn view_source(&self, desc: TextureDescriptor, pitch: u64) -> Option<&Texture> {
        let root = self.texture.descriptor();
        if pitch != self.pitch || desc.usage.is_empty() || !root.usage.contains(desc.usage) {
            return None;
        }
        let mut expected = desc;
        expected.usage = root.usage;
        // Buffer::new_texture derives storage mode from the buffer.
        expected.storage_mode = root.storage_mode;
        expected.swizzle = root.swizzle;
        (expected == *root).then_some(&self.texture)
    }
}

struct Plane {
    id: u64,
    desc: TextureDescriptor,
    pitch: u64,
    logical: Option<u64>,
    length: usize,
    negotiated: bool,
}

impl Plane {
    #[cfg(test)]
    fn decode(payload: &[u8]) -> Res<Self> {
        Self::decode_with_layout(payload, |_| None)
    }

    fn decode_with_layout(
        payload: &[u8],
        layout: impl FnOnce(&TextureDescriptor) -> Option<(u64, u64)>,
    ) -> Res<Self> {
        let mut r = Rd::new(payload);
        let id = r.u64();
        let (width, height, format, usage) = (r.u32(), r.u32(), r.u32(), r.u32());
        let pitch = r.u64();
        // Broker requests append logical and mapped lengths to the legacy request.
        let sizes = (payload.len() == 48).then(|| (r.u64(), r.u64()));
        if r.short || r.at != payload.len() || id == 0 || width == 0 || height == 0 {
            return Err("invalid surface allocation request".into());
        }
        let format = PixelFormat::try_from(format).map_err(err("surface format"))?;
        if !matches!(format, PixelFormat::RGBA8Unorm | PixelFormat::BGRA8Unorm) {
            return Err("unsupported surface layout".into());
        }
        let mut desc = TextureDescriptor::new(TextureType::Type2D, format, width, height);
        desc.storage_mode = StorageMode::Shared;
        desc.usage = TextureUsage::try_from(usage).map_err(err("surface usage"))?;
        let negotiated = pitch == 0 && sizes.is_some_and(|(_, mapped)| mapped == 0);
        let (pitch, sizes) = if negotiated {
            let (pitch, required) = layout(&desc).ok_or("no external linear surface layout")?;
            if pitch > i32::MAX as u64 || pitch % 64 != 0 {
                return Err("driver pitch violates IOSurface limits".into());
            }
            let rows = pitch.checked_mul(height.into()).ok_or("surface size overflow")?;
            let logical = match sizes {
                Some((fixed, _)) if fixed != 0 => fixed,
                _ => rows,
            };
            if logical < rows || logical > i32::MAX as u64 {
                return Err("driver layout exceeds IOSurface length".into());
            }
            let mapped = required.max(logical).checked_next_multiple_of(PAGE)
                .ok_or("surface size overflow")?;
            (pitch, Some((logical, mapped)))
        } else {
            (pitch, sizes)
        };
        if pitch < u64::from(width) * 4 || pitch % 4 != 0 {
            return Err("unsupported surface pitch".into());
        }
        let span = pitch
            .checked_mul(height.into())
            .ok_or("surface size exceeds buffer limit")?;
        let minimum = span
            .checked_add(PAGE - 1)
            .ok_or("surface size exceeds buffer limit")?
            & !(PAGE - 1);
        let (bytes, mapped) = sizes.unwrap_or((minimum, minimum));
        if bytes < span || bytes > mapped || mapped < minimum || mapped % PAGE != 0
            || mapped - bytes >= 65536 || bytes - span >= 65536
            || mapped > metal2vulkan_runtime::MAX_BUFFER_LENGTH || mapped > isize::MAX as u64
        {
            return Err("invalid logical IOSurface length".into());
        }
        Ok(Self {
            id,
            desc,
            pitch,
            logical: sizes.map(|(bytes, _)| bytes),
            length: mapped as usize,
            negotiated,
        })
    }
}

impl State {
    pub(super) fn alloc_surface(&mut self, payload: &[u8]) -> Res<(u64, File, u32)> {
        let mut baseline = None;
        let Plane { id, desc, pitch, logical, length, negotiated } = Plane::decode_with_layout(
            payload, |desc| {
                baseline = self.device.unpublished_surface_layout(desc);
                baseline
            },
        )?;
        let mapped = length as u64;
        let bytes = logical.unwrap_or(mapped);
        if self.objs.contains_key(&id) {
            return Err("surface id already in use".into());
        }
        let raw = unsafe {
            libc::memfd_create(
                c"mtlvk-surface".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        // SAFETY: raw is the newly created, exclusively owned fd.
        let file = unsafe { File::from_raw_fd(raw) };
        let meta = file.metadata().map_err(err("surface fstat"))?;
        let rc = unsafe { libc::posix_fallocate(raw, 0, length as libc::off_t) };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc).to_string());
        }
        if unsafe {
            libc::fcntl(
                raw,
                libc::F_ADD_SEALS,
                libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL,
            )
        } < 0
        {
            return Err(io::Error::last_os_error().to_string());
        }
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                raw,
                0,
            )
        };
        if base == libc::MAP_FAILED {
            return Err(io::Error::last_os_error().to_string());
        }
        let map = Arc::new(Mapping {
            base: base.cast(),
            len: length,
        });
        let keep = map.clone();
        // SAFETY: the release retains the complete writable mapping for all GPU users.
        let (block, _) = unsafe {
            self.device.import_host_memory(
                NonNull::new(map.base).ok_or("null mapping")?,
                length as u64,
                Some(Box::new(move || drop(keep))),
            )
        }
        .map_err(err("surface host import"))?;
        let buf = self
            .device
            .new_buffer(block.id, 0, mapped, None)
            .map_err(err("surface buffer"))?;
        // The runtime needs the complete imported block for the fresh transition. The
        // buffer exposed by BUF_NEW still has the caller's logical size.
        let logical_buffer = if bytes == mapped {
            buf.clone()
        } else {
            self.device.new_buffer(block.id, 0, bytes, None).map_err(err("surface logical buffer"))?
        };
        let device = self.device.clone();
        let mut make = |candidate: TextureDescriptor, direct: bool| {
            self.indexed(id, candidate.pixel_format, candidate.usage, |_, index| {
                // SAFETY: no fd or object has escaped. Failed candidates are dropped
                // before another image can use these still-unpublished pages.
                let texture = unsafe { buf.new_unpublished_surface_texture(&candidate, index, pitch) }
                    .map_err(err("surface texture"))?;
                if direct && !texture.host_reads() {
                    return Err("driver layout could not bind shared pages".into());
                }
                Ok(texture)
            })
        };
        let base_usage = TextureUsage::SHADER_READ | TextureUsage::RENDER_TARGET;
        let mut promoted = None;
        if logical.is_some() && desc.usage == base_usage {
            let base = baseline.or_else(|| device.unpublished_surface_layout(&desc));
            if let Some(layout) = base.filter(|&(row, size)| row == pitch && size <= mapped) {
                let write = TextureUsage::SHADER_WRITE;
                let view = TextureUsage::PIXEL_FORMAT_VIEW;
                for extra in [write | view, view, write] {
                    let mut candidate = desc;
                    candidate.usage |= extra;
                    if device.unpublished_surface_layout(&candidate) == Some(layout) {
                        if let Ok(texture) = make(candidate, true) {
                            promoted = Some(texture);
                            break;
                        }
                    }
                }
            }
        }
        let t = match promoted {
            Some(texture) => texture,
            None => make(desc, negotiated)?,
        };
        // The initial transition has retired. Initialize even the page-rounded tail before export.
        unsafe { map.base.write_bytes(0, length) };
        let rid = t.gpu_resource_id().to_bits();
        if logical.is_some() {
            let key = (meta.dev(), meta.ino());
            let plane = Arc::new(BrokerPlane {
                key,
                buffer: logical_buffer,
                texture: t.clone(),
                pitch,
                _index: SurfaceIndex(self.idx.remove(&id)),
            });
            SURFACES.lock().unwrap().insert(key, Arc::downgrade(&plane));
            self.broker_planes.insert(id, plane);
        }
        self.objs.insert(id, Obj::Tex(t));
        self.kinds.insert(id, (Kind::TexOverBuf, 0));
        crate::bufstate::imported(false);
        // Legacy requests reserve reply word 1 as zero.
        let reply_pitch = if negotiated { pitch as u32 } else { 0 };
        Ok((rid, file, reply_pitch))
    }
}

/// Attach one fd to the first byte of a framed reply. Hold the connection writer across
/// both writes so an asynchronous command-buffer completion cannot split the frame.
pub(super) fn send_reply(
    stream: &mut UnixStream,
    seq: u64,
    result: Res<(u64, File, u32)>,
) -> io::Result<()> {
    let mut w = Wr::default();
    w.u32(TEX_ALLOC_SURFACE | REPLY).u32(16).u64(seq);
    let (rid, file, pitch) = match result {
        Ok(pair) => pair,
        Err(reason) => {
            eprintln!("mtlvk: TEX_ALLOC_SURFACE: {reason}");
            w.i32(-1).u32(0).u64(0);
            return stream.write_all(&w.0);
        }
    };
    w.i32(0).u32(pitch).u64(rid);
    let mut iov = libc::iovec {
        iov_base: w.0.as_mut_ptr().cast(),
        iov_len: w.0.len(),
    };
    let mut control = [0usize; 8];
    // SAFETY: control has cmsghdr alignment and space for one fd. All pointers
    // remain valid through sendmsg. A short send still delivers the fd exactly once.
    let sent = unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as _) as _;
        let cm = libc::CMSG_FIRSTHDR(&msg);
        (*cm).cmsg_level = libc::SOL_SOCKET;
        (*cm).cmsg_type = libc::SCM_RIGHTS;
        (*cm).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as _) as _;
        libc::CMSG_DATA(cm).cast::<RawFd>().write(file.as_raw_fd());
        loop {
            let n = libc::sendmsg(stream.as_raw_fd(), &msg, libc::MSG_NOSIGNAL);
            if n > 0 {
                break n as usize;
            }
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    };
    stream.write_all(&w.0[sent..])
}

pub(super) fn dispatch<T>(
    op: u32,
    seq: u64,
    supplied_fd: bool,
    allocate: impl FnOnce() -> Res<T>,
) -> Option<Res<T>> {
    if op != TEX_ALLOC_SURFACE {
        return None;
    }
    Some(if seq == 0 || supplied_fd {
        Err("surface allocation requires a reply and accepts no backing fd".into())
    } else {
        allocate()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_pages_never_reach_allocator() {
        assert!(dispatch::<()>(TEX_NEW_BUF, 1, true, || panic!()).is_none());
        assert!(dispatch::<()>(TEX_NEW_BUF, 1, false, || panic!()).is_none());
        assert!(dispatch::<()>(TEX_ALLOC_SURFACE, 1, true, || panic!())
            .unwrap()
            .is_err());
        assert!(dispatch::<()>(TEX_ALLOC_SURFACE, 0, false, || panic!())
            .unwrap()
            .is_err());
        assert_eq!(dispatch(TEX_ALLOC_SURFACE, 1, false, || Ok(7)), Some(Ok(7)));
        assert!(
            dispatch::<()>(TEX_ALLOC_SURFACE, 1, false, || Err("import refused".into()))
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn tight_and_padded_rows_cover_the_entire_plane() {
        let request = |pitch| {
            let mut w = Wr::default();
            w.u64(1).u32(64).u32(16).u32(80).u32(5).u64(pitch);
            w.0
        };
        assert_eq!(Plane::decode(&request(256)).unwrap().length, 4096);
        assert_eq!(Plane::decode(&request(260)).unwrap().length, 8192);
        for invalid in [0, 252, 257, u64::MAX - 3] {
            assert!(Plane::decode(&request(invalid)).is_err());
        }
        assert!(Plane::decode(&request(256)[..31]).is_err());
    }

    #[test]
    fn broker_accepts_whole_texel_compose_rows() {
        let request = |height, pitch, logical, mapped| {
            let mut w = Wr::default();
            w.u64(1).u32(1206).u32(height).u32(80).u32(5)
                .u64(pitch).u64(logical).u64(mapped);
            dispatch(TEX_ALLOC_SURFACE, 1, false, || Plane::decode(&w.0)).unwrap()
        };
        for (height, pitch) in [(8, 4864), (8, 4868), (2622, 4864)] {
            let bytes = u64::from(height) * pitch;
            let mapped = (bytes + PAGE - 1) & !(PAGE - 1);
            let plane = request(height, pitch, bytes, mapped).unwrap();
            assert_eq!((plane.pitch, plane.logical, plane.length), (pitch, Some(bytes), mapped as usize));
        }
        assert!(request(8, 4820, 38912, 40960).is_err());
        assert!(request(8, 4865, 38920, 40960).is_err());
        assert!(request(8, 4864, 38911, 40960).is_err());
        assert!(request(8, 4864, 38912, 36864).is_err());
        assert!(request(8, 4864, 38912, 40959).is_err());
    }

    #[test]
    fn driver_pitch_requires_an_implicit_broker_layout() {
        let mut w = Wr::default();
        w.u64(1).u32(804).u32(968).u32(80).u32(5).u64(0).u64(0).u64(0);
        let decode = |pitch, required| Plane::decode_with_layout(&w.0, |_| Some((pitch, required)));
        let plane = decode(3264, 3264 * 968).unwrap();
        assert_eq!(plane.logical, Some(3264 * 968));
        for pitch in [0, 3200, 3216, 1 << 32] {
            assert!(decode(pitch, 0).is_err());
        }
        assert!(decode(3264, u64::MAX).is_err());
        let fixed = 3264u64 * 968 + 64;
        w.0[32..40].copy_from_slice(&fixed.to_le_bytes());
        assert_eq!(Plane::decode_with_layout(&w.0, |_| Some((3264, 0))).unwrap().logical, Some(fixed));
        w.0[40] = 1;
        assert!(Plane::decode_with_layout(&w.0, |_| panic!()).is_err());
    }

    #[test]
    #[ignore = "requires the qualification lavapipe ICD with coherent host imports"]
    fn negotiated_compose_surfaces_are_direct() {
        let (device, _) = crate::open_device().unwrap();
        let mut state = State::new(device.clone(), Arc::new(|_, _, _| {})).unwrap();
        for (id, w, h) in [(1, 804, 1556), (2, 804, 1748), (3, 804, 968), (4, 1206, 2622)] {
            let mut request = Wr::default();
            request.u64(id).u32(w).u32(h).u32(80).u32(5).u64(0).u64(0).u64(0);
            let before = device.counters().metrics();
            let (_, fd, pitch) = state.alloc_surface(&request.0).unwrap();
            let after = device.counters().metrics();
            assert_eq!(after.fresh_host_textures - before.fresh_host_textures, 1);
            assert_eq!(after.unpublished_textures_staged, before.unpublished_textures_staged);
            let bytes = u64::from(pitch) * u64::from(h);
            assert_eq!(state.broker_planes[&id].buffer.length(), bytes);
            assert!(pitch >= 4 * w && pitch % 64 == 0 && fd.metadata().unwrap().len() >= bytes);

            let mut client = State::new(device.clone(), Arc::new(|_, _, _| {})).unwrap();
            let mut buffer = Wr::default();
            buffer.u64(10).u64(bytes).u64(0).u64(0).u32(1).u32(1);
            let reply = client.handle(BUF_NEW, &buffer.0, Some(fd.into())).unwrap();
            assert_eq!(reply.len(), 20);
            let mut texture = Wr::default();
            texture.u64(11).u64(10).u32(2).u32(80).u64(w.into()).u64(h.into()).u64(1)
                .u32(1).u32(1).u64(1).u64(0).u64(1).u32(0x05040302).u32(1)
                .u64(0).u64(pitch.into()).u32(1).u32(0).u32(1);
            assert_eq!(client.handle(TEX_NEW_BUF, &texture.0, None).unwrap()[0], 0);
            assert!(Arc::ptr_eq(&client.broker_planes[&11], &state.broker_planes[&id]));
        }
    }

    #[test]
    #[ignore = "requires the qualification lavapipe ICD with coherent host imports"]
    fn lavapipe_publishes_initialized_direct_and_staged_planes() {
        use std::os::unix::fs::FileExt;
        let (device, _) = crate::open_device().unwrap();
        let mut state = State::new(device.clone(), Arc::new(|_, _, _| {})).unwrap();
        for (id, width, pitch, length, direct) in [
            (1, 64, 256, 4096, true),
            (2, 64, 260, 4096, false),
            (3, 1206, 4864, 40960, true),
            (4, 1206, 4868, 40960, false),
        ] {
            let mut w = Wr::default();
            w.u64(id).u32(width).u32(8).u32(70).u32(5).u64(pitch);
            if width == 1206 {
                w.u64(pitch * 8).u64(length as u64);
            }
            let before = device.counters().metrics();
            let (_, file, _) = state.alloc_surface(&w.0).unwrap();
            let after = device.counters().metrics();
            assert_eq!(
                after.fresh_host_textures - before.fresh_host_textures,
                u64::from(direct)
            );
            assert_eq!(
                after.unpublished_textures_staged - before.unpublished_textures_staged,
                u64::from(!direct)
            );
            let mut pages = vec![0xff; length];
            file.read_exact_at(&mut pages, 0).unwrap();
            assert!(pages.iter().all(|&b| b == 0));
            assert!(state.tex(id).is_ok());
            assert!(state.alloc_surface(&w.0).is_err());
        }
    }

    #[test]
    #[ignore = "requires the qualification lavapipe ICD"]
    fn broker_reopen_preserves_published_pixels_and_tail() {
        use std::os::unix::fs::FileExt;

        let (device, _) = crate::open_device().unwrap();
        let mut broker = State::new(device.clone(), Arc::new(|_, _, _| {})).unwrap();
        let mut metal = State::new(device, Arc::new(|_, _, _| {})).unwrap();
        let mut request = Wr::default();
        request.u64(1).u32(64).u32(8).u32(80).u32(5).u64(256).u64(2048).u64(4096);
        let (_, file, _) = broker.alloc_surface(&request.0).unwrap();
        let pattern: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
        file.write_all_at(&pattern, 0).unwrap();

        let mut buffer = Wr::default();
        buffer.u64(2).u64(2048).u64(0).u64(0).u32(1).u32(1);
        let reply = metal.handle(BUF_NEW, &buffer.0, Some(file.try_clone().unwrap().into())).unwrap();
        assert_eq!(reply.len(), 20);
        assert_eq!(metal.buf(2).unwrap().length(), 2048);
        let mut tex = Wr::default();
        tex.u64(3).u64(2).u32(2).u32(80).u64(64).u64(8).u64(1)
            .u32(1).u32(1).u64(1).u64(0).u64(4).u32(0x05040302).u32(1)
            .u64(0).u64(256).u32(1).u32(0).u32(1);
        drop(broker);
        assert_eq!(metal.handle(TEX_NEW_BUF, &tex.0, None).unwrap()[0], 0);
        assert!(metal.broker_planes.contains_key(&3));
        let mut observed = vec![0; pattern.len()];
        file.read_exact_at(&mut observed, 0).unwrap();
        assert_eq!(observed, pattern);

        // An unrelated fd of the same size and with the same data has no broker identity.
        let raw = unsafe { libc::memfd_create(c"ordinary".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(raw >= 0);
        let ordinary = unsafe { File::from_raw_fd(raw) };
        ordinary.set_len(4096).unwrap();
        ordinary.write_all_at(&pattern, 0).unwrap();
        buffer.0[..8].copy_from_slice(&4u64.to_le_bytes());
        let reply = metal.handle(BUF_NEW, &buffer.0, Some(ordinary.try_clone().unwrap().into())).unwrap();
        assert_eq!(reply.len(), 16);
        assert_eq!(reply[0], 0);
        tex.0[..8].copy_from_slice(&5u64.to_le_bytes());
        tex.0[8..16].copy_from_slice(&4u64.to_le_bytes());
        assert_eq!(metal.handle(TEX_NEW_BUF, &tex.0, None).unwrap()[0], 0);
        assert!(!metal.broker_planes.contains_key(&5));
        ordinary.read_exact_at(&mut observed, 0).unwrap();
        assert_eq!(observed, pattern);
    }

    #[test]
    fn only_a_success_reply_publishes_an_fd() {
        let (mut tx, mut rx) = UnixStream::pair().unwrap();
        for success in [false, true] {
            let result = if success {
                Ok((42, File::open("/dev/null").unwrap(), 3264))
            } else {
                Err("unsupported".into())
            };
            send_reply(&mut tx, 9, result).unwrap();
            let (header, fd) = recv_header(rx.as_raw_fd()).unwrap();
            let fd = fd.map(|raw| unsafe { OwnedFd::from_raw_fd(raw) });
            assert_eq!(fd.is_some(), success);
            let mut h = Rd::new(&header);
            assert_eq!(
                (h.u32(), h.u32(), h.u64()),
                (TEX_ALLOC_SURFACE | REPLY, 16, 9)
            );
            let mut body = [0; 16];
            rx.read_exact(&mut body).unwrap();
            let mut b = Rd::new(&body);
            assert_eq!(
                (b.i32(), b.u32(), b.u64()),
                if success { (0, 3264, 42) } else { (-1, 0, 0) }
            );
        }
    }
}

#[cfg(test)]
mod multi_usage {
    use super::*;
    use std::os::unix::fs::FileExt;

    #[test]
    #[ignore = "requires the qualification lavapipe ICD with mutable coherent storage images"]
    fn lavapipe_storage_and_format_views_share_broker_pages() {
        let (device, gpu) = crate::open_device().unwrap();
        assert!(gpu.name.to_lowercase().contains("llvmpipe"), "{}", gpu.name);
        let mut broker = State::new(device.clone(), Arc::new(|_, _, _| {})).unwrap();
        let mut client = State::new(device.clone(), Arc::new(|_, _, _| {})).unwrap();
        let before = device.counters().metrics();
        let mut req = Wr::default();
        req.u64(1).u32(804).u32(968).u32(80).u32(5).u64(0).u64(0).u64(0);
        let (_, fd, pitch) = broker.alloc_surface(&req.0).unwrap();
        let root = &broker.broker_planes[&1];
        assert_eq!(root.texture.descriptor().usage, TextureUsage::try_from(23u32).unwrap());

        let mut buf = Wr::default();
        buf.u64(2).u64(u64::from(pitch) * 968).u64(0).u64(0).u32(1).u32(1);
        let reopened = client.handle(BUF_NEW, &buf.0, Some(fd.try_clone().unwrap().into())).unwrap();
        assert_eq!(reopened.len(), 20);
        for (id, usage) in [(3, 7), (4, 17)] {
            let mut tex = Wr::default();
            tex.u64(id).u64(2).u32(2).u32(80).u64(804).u64(968).u64(1)
                .u32(1).u32(1).u64(1).u64(0).u64(usage).u32(0x05040302).u32(1)
                .u64(0).u64(pitch.into()).u32(1).u32(0).u32(1);
            assert_eq!(client.handle(TEX_NEW_BUF, &tex.0, None).unwrap()[..4], [0; 4]);
            assert!(Arc::ptr_eq(&client.broker_planes[&id], root));
            assert!(client.tex(id).unwrap().host_reads());
        }
        // Reinterpret BGRA as RGBA, a view beyond the unflagged sRGB sibling.
        let mut view = Wr::default();
        view.u64(5).u64(4).u32(70).u32(2).u64(0).u64(1).u64(0).u64(1).u32(0).u32(0);
        assert_eq!(client.handle(TEX_VIEW, &view.0, None).unwrap()[..4], [0; 4]);
        assert!(Arc::ptr_eq(&client.broker_planes[&5], root));
        assert!(client.tex(5).unwrap().host_reads());

        // Reuse mtlprobe's checked-in metallib and its fill_tex and sample_tex kernels.
        let header = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/metal/shaders/probe_metallib.h"));
        let (_, array) = header.split_once('{').unwrap();
        let (array, _) = array.split_once('}').unwrap();
        let bytes: Vec<_> = array.split(',').map(|word|
            u8::from_str_radix(word.trim().strip_prefix("0x").unwrap(), 16).unwrap()
        ).collect();
        let library = Library::parse(&bytes).unwrap();
        let pipeline = |name: &str| {
            let function = FunctionDescriptor::new(library.function(name).unwrap());
            let desc = ComputePipelineDescriptor::new(StageSource::Function(function));
            device.new_compute_pipeline_state(&desc, sampler_ids).unwrap()
        };
        let queue = device.new_command_queue(4).unwrap();
        let finish = |cb: &CommandBuffer| {
            cb.commit().unwrap();
            cb.wait_until_completed().unwrap();
            assert_eq!(cb.status(), CommandBufferStatus::Completed);
        };
        let writer = queue.command_buffer().unwrap();
        let mut enc = writer.compute_command_encoder(DispatchType::Serial).unwrap();
        enc.set_compute_pipeline_state(&pipeline("fill_tex")).unwrap();
        enc.set_texture(Some(client.tex(3).unwrap()), 0).unwrap();
        enc.dispatch_threads([4, 4, 1], [4, 4, 1]).unwrap();
        enc.end_encoding();
        finish(&writer);
        // At (2,3) fill_tex wrote RGBA (2,3,5,255) in byte units.
        let mut pixel = [0; 4];
        fd.read_exact_at(&mut pixel, 3 * u64::from(pitch) + 8).unwrap();
        assert_eq!(pixel, [5, 3, 2, 255]);

        let sampler_index = take_index(IndexClass::Sampler).unwrap();
        let sampler = device.new_sampler_state(&SamplerDescriptor::default(), sampler_index).unwrap();
        client.objs.insert(6, Obj::Sampler(sampler));
        client.hold_index(6, IndexClass::Sampler, Some(sampler_index));
        let size = 804 * 4 * 16;
        let block = device.take_block(MemoryClass::Shared, size).unwrap();
        let output = device.new_buffer(block.id, 0, size, None).unwrap();
        let reader = queue.command_buffer().unwrap();
        let mut enc = reader.compute_command_encoder(DispatchType::Serial).unwrap();
        enc.set_compute_pipeline_state(&pipeline("sample_tex")).unwrap();
        enc.set_texture(Some(client.tex(5).unwrap()), 0).unwrap();
        enc.set_sampler_state(Some(client.sampler(6).unwrap()), 0).unwrap();
        enc.set_buffer(Some(&output), 0, 0).unwrap();
        enc.dispatch_threads([4, 4, 1], [4, 4, 1]).unwrap();
        enc.end_encoding();
        finish(&reader);
        // SAFETY: sample_tex wrote one float4 per invoked coordinate, and has retired.
        let values = unsafe { output.contents().unwrap().as_ptr().cast::<[f32; 4]>().add(3 * 804 + 2).read() };
        assert_eq!(values.map(|v| (v * 255.0).round() as u32), [5, 3, 2, 255]);
        let after = device.counters().metrics();
        assert_eq!(after.fresh_host_textures - before.fresh_host_textures, 1);
        assert_eq!(after.unpublished_textures_staged, before.unpublished_textures_staged);
        assert_eq!(after.over_copies, before.over_copies);
        assert_eq!(after.over_copy_bytes, before.over_copy_bytes);
        device.release_block(block).unwrap();
    }
}
