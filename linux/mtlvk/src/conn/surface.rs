//! Allocate a single Compose color plane. Only the reply can carry its backing fd.
use super::*;
use std::fs::File;
use std::io;

struct Plane {
    id: u64,
    desc: TextureDescriptor,
    pitch: u64,
    length: usize,
}

impl Plane {
    fn decode(payload: &[u8]) -> Res<Self> {
        let mut r = Rd::new(payload);
        let id = r.u64();
        let (width, height, format, usage) = (r.u32(), r.u32(), r.u32(), r.u32());
        let pitch = r.u64();
        if r.short || r.at != payload.len() || id == 0 || width == 0 || height == 0 {
            return Err("invalid surface allocation request".into());
        }
        let format = PixelFormat::try_from(format).map_err(err("surface format"))?;
        if !matches!(format, PixelFormat::RGBA8Unorm | PixelFormat::BGRA8Unorm)
            || pitch < u64::from(width) * 4
            || pitch % 4 != 0
        {
            return Err("unsupported surface layout".into());
        }
        let mut desc = TextureDescriptor::new(TextureType::Type2D, format, width, height);
        desc.storage_mode = StorageMode::Shared;
        desc.usage = TextureUsage::try_from(usage).map_err(err("surface usage"))?;
        let length = pitch
            .checked_mul(height.into())
            .and_then(|n| n.checked_add(PAGE - 1))
            .map(|n| n & !(PAGE - 1))
            .filter(|&n| n <= metal2vulkan_runtime::MAX_BUFFER_LENGTH)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n <= isize::MAX as usize)
            .ok_or("surface size exceeds buffer limit")?;
        Ok(Self {
            id,
            desc,
            pitch,
            length,
        })
    }
}

impl State {
    pub(super) fn alloc_surface(&mut self, payload: &[u8]) -> Res<(u64, File)> {
        let Plane {
            id,
            desc,
            pitch,
            length,
        } = Plane::decode(payload)?;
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
            .new_buffer(block.id, 0, length as u64, None)
            .map_err(err("surface buffer"))?;
        let t = self.indexed(id, desc.pixel_format, desc.usage, |_, index| {
            // SAFETY: this request made the entire allocation. No fd, buffer id or image has escaped.
            unsafe { buf.new_unpublished_surface_texture(&desc, index, pitch) }
                .map_err(err("surface texture"))
        })?;
        // The initial transition has retired. Initialize even the page-rounded tail before export.
        unsafe { map.base.write_bytes(0, length) };
        let rid = t.gpu_resource_id().to_bits();
        self.objs.insert(id, Obj::Tex(t));
        self.kinds.insert(id, (Kind::TexOverBuf, 0));
        crate::bufstate::imported(false);
        Ok((rid, file))
    }
}

/// Attach one fd to the first byte of a framed reply. Hold the connection writer across
/// both writes so an asynchronous command-buffer completion cannot split the frame.
pub(super) fn send_reply(
    stream: &mut UnixStream,
    seq: u64,
    result: Res<(u64, File)>,
) -> io::Result<()> {
    let mut w = Wr::default();
    w.u32(TEX_ALLOC_SURFACE | REPLY).u32(16).u64(seq);
    let (rid, file) = match result {
        Ok(pair) => pair,
        Err(reason) => {
            eprintln!("mtlvk: TEX_ALLOC_SURFACE: {reason}");
            w.i32(-1).u32(0).u64(0);
            return stream.write_all(&w.0);
        }
    };
    w.i32(0).u32(0).u64(rid);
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
    #[ignore = "requires the qualification lavapipe ICD with coherent host imports"]
    fn lavapipe_publishes_initialized_direct_and_staged_planes() {
        use std::os::unix::fs::FileExt;
        let (device, _) = crate::open_device().unwrap();
        let mut state = State::new(device.clone(), Arc::new(|_, _, _| {})).unwrap();
        for (id, pitch, length) in [(1, 256, 4096), (2, 260, 4096)] {
            let mut w = Wr::default();
            w.u64(id).u32(64).u32(8).u32(70).u32(5).u64(pitch);
            let before = device.counters().metrics();
            let (_, file) = state.alloc_surface(&w.0).unwrap();
            let after = device.counters().metrics();
            assert_eq!(
                after.fresh_host_textures - before.fresh_host_textures,
                u64::from(id == 1)
            );
            assert_eq!(
                after.unpublished_textures_staged - before.unpublished_textures_staged,
                u64::from(id == 2)
            );
            let mut pages = vec![0xff; length];
            file.read_exact_at(&mut pages, 0).unwrap();
            assert!(pages.iter().all(|&b| b == 0));
            assert!(state.tex(id).is_ok());
            assert!(state.alloc_surface(&w.0).is_err());
        }
    }

    #[test]
    fn only_a_success_reply_publishes_an_fd() {
        let (mut tx, mut rx) = UnixStream::pair().unwrap();
        for success in [false, true] {
            let result = if success {
                Ok((42, File::open("/dev/null").unwrap()))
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
                if success { (0, 0, 42) } else { (-1, 0, 0) }
            );
        }
    }
}
