// sdkcov P29 (issue #255): RealityKit ShaderGraphMaterial drawn, and the Metal pieces such materials are built from:
// a fragment function calling a [[visible]] function of another library (the pipeline's fragmentLinkedFunctions),
// which reads textures and a sampler from an untyped `constant void*` argument buffer, encoded with an argument
// encoder made from MTLArgumentDescriptors; function constants; residency through useResource / useHeap.
import Foundation
import CoreGraphics
#if canImport(Metal)
import Metal
#endif
#if canImport(RealityKit) && !os(watchOS)
import RealityKit
#endif

#if canImport(RealityKit) && !os(watchOS)
/// hand-written MaterialX materials (no Reality Composer Pro): an unlit RealityKit surface and a preview surface lit
/// by its emission only, both colored by the material's own input (Tint)
let p29UnlitUSDA = """
#usda 1.0
def Xform "Root"
{
    def Material "M"
    {
        color3f inputs:Tint = (1, 0, 0)
        token outputs:mtlx:surface.connect = </Root/M/Surf.outputs:out>

        def Shader "Surf"
        {
            uniform token info:id = "ND_realitykit_unlit_surfaceshader"
            color3f inputs:color.connect = </Root/M.inputs:Tint>
            bool inputs:applyPostProcessToneMap = 0
            token outputs:out
        }
    }
}
"""
/// an unlit surface whose color is sampled from the material's texture input (Tex), set at run time
let p29TextureUSDA = """
#usda 1.0
def Xform "Root"
{
    def Material "M"
    {
        asset inputs:Tex = @@
        token outputs:mtlx:surface.connect = </Root/M/Surf.outputs:out>

        def Shader "Img"
        {
            uniform token info:id = "ND_image_color3"
            asset inputs:file.connect = </Root/M.inputs:Tex>
            color3f outputs:out
        }

        def Shader "Surf"
        {
            uniform token info:id = "ND_realitykit_unlit_surfaceshader"
            color3f inputs:color.connect = </Root/M/Img.outputs:out>
            bool inputs:applyPostProcessToneMap = 0
            token outputs:out
        }
    }
}
"""
let p29EmissiveUSDA = """
#usda 1.0
def Xform "Root"
{
    def Material "M"
    {
        color3f inputs:Tint = (1, 0, 0)
        token outputs:mtlx:surface.connect = </Root/M/Surf.outputs:out>

        def Shader "Surf"
        {
            uniform token info:id = "ND_UsdPreviewSurface_surfaceshader"
            color3f inputs:diffuseColor = (0, 0, 0)
            color3f inputs:emissiveColor.connect = </Root/M.inputs:Tint>
            float inputs:roughness = 1
            token outputs:out
        }
    }
}
"""
#endif

#if canImport(Metal)
/// the entry library: a full-screen triangle whose fragment function hands its untyped argument buffer to a
/// [[visible]] function it only declares (as a RealityKit surface pipeline does with a material's function)
let p29EntrySource = """
#include <metal_stdlib>
using namespace metal;
struct VOut { float4 pos [[position]]; float2 uv; };
vertex VOut p29_vs(uint vid [[vertex_id]]) {
    float2 p = float2((vid << 1) & 2, vid & 2);
    VOut o; o.pos = float4(p * 2.0f - 1.0f, 0.0f, 1.0f); o.uv = float2(p.x, 1.0f - p.y); return o;
}
constant bool p29Green [[function_constant(0)]];
constant float p29Scale [[function_constant(1)]];
[[visible]] void p29_surface(thread half4* out, float2 uv, const constant void* params);
fragment half4 p29_fs(VOut in [[stage_in]], const constant void* params [[buffer(0)]]) {
    half4 c = half4(0.0h);
    p29_surface(&c, in.uv, params);
    if (p29Green) c.g = half(p29Scale);
    return c;
}
"""
/// the material library: the [[visible]] function, which reads its parameters as a struct
let p29SurfaceSource = """
#include <metal_stdlib>
using namespace metal;
struct P29Params {
    texture2d<half, access::sample> tex [[id(0)]];
    sampler smp [[id(1)]];
    float gain [[id(2)]];
};
[[visible]] void p29_surface(thread half4* out, float2 uv, constant P29Params* p) {
    *out = p->tex.sample(p->smp, uv) * half(p->gain);
}
"""
#endif

extension Registry {
    static var p29shadergraph: [Check] {
        var c: [Check] = []
        #if canImport(RealityKit) && !os(watchOS) && !os(visionOS)
        for (name, usda) in [("unlit", p29UnlitUSDA), ("emissive", p29EmissiveUSDA)] {
            c.append(check("RealityKit", "shader-graph-material-renders-\(name)", timeout: 90) {
                let m = try await ShaderGraphMaterial(named: "/Root/M", from: Data(usda.utf8))
                let (_, px) = try await p2Main { try await p2RealityRender([ModelEntity(mesh: .generateBox(size: 0.5), materials: [m])]) }
                let mid = px(32, 32), corner = px(2, 2)
                // BGRA: the box is the material's red, the background the clear blue
                try expect(corner[0] > 180 && corner[2] < 80, "background pixel BGRA \(corner)")
                try expect(mid[2] > 180 && mid[0] < 80 && mid[1] < 80, "box pixel BGRA \(mid) (the material's red)")
                return "middle BGRA \(mid), corner \(corner)"
            })
        }
        c.append(check("RealityKit", "shader-graph-material-renders-texture", timeout: 90) {
            var m = try await ShaderGraphMaterial(named: "/Root/M", from: Data(p29TextureUSDA.utf8))
            // a 2x2 red texture for the material's texture input
            let red: [UInt8] = [255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255]
            guard let prov = CGDataProvider(data: Data(red) as CFData),
                  let img = CGImage(width: 2, height: 2, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: 8, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                    bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue), provider: prov, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
            else { throw Fail("no CGImage") }
            let tex = try await TextureResource(image: img, options: .init(semantic: .color))
            try m.setParameter(name: "Tex", value: .textureResource(tex))
            let (_, px) = try await p2Main { try await p2RealityRender([ModelEntity(mesh: .generateBox(size: 0.5), materials: [m])]) }
            let mid = px(32, 32), corner = px(2, 2)
            try expect(corner[0] > 180 && corner[2] < 80, "background pixel BGRA \(corner)")
            try expect(mid[2] > 180 && mid[0] < 80 && mid[1] < 80, "box pixel BGRA \(mid) (the texture's red)")
            return "middle BGRA \(mid), corner \(corner)"
        })
        #endif
        #if canImport(Metal)
        c.append(check("Metal", "linked-visible-function-argument-encoder-render", timeout: 90) {
            let dev = try p2Dev()
            let entry = try await dev.makeLibrary(source: p29EntrySource, options: nil)
            let surf = try await dev.makeLibrary(source: p29SurfaceSource, options: nil)
            // function constants: the fragment function's, as MTLFunctionConstant objects
            let fs0 = try p2Fn(entry, "p29_fs")
            let consts = fs0.functionConstantsDictionary.values.sorted { $0.index < $1.index }
                .map { "\($0.name):\($0.type.rawValue):\($0.index):\($0.required)" }
            try expect(consts == ["p29Green:\(MTLDataType.bool.rawValue):0:true", "p29Scale:\(MTLDataType.float.rawValue):1:true"], "function constants \(consts)")
            let cv = MTLFunctionConstantValues()
            var green = true, scale: Float = 1
            cv.setConstantValue(&green, type: .bool, index: 0); cv.setConstantValue(&scale, type: .float, index: 1)
            let fs = try await entry.makeFunction(name: "p29_fs", constantValues: cv)
            let sf = try p2Fn(surf, "p29_surface")
            try expect(sf.functionType == .visible, "p29_surface type \(sf.functionType.rawValue)")
            // the argument buffer's layout from descriptors (texture, sampler, float), as frameworks encode material
            // parameters for an untyped buffer
            let a0 = MTLArgumentDescriptor(); a0.dataType = .texture; a0.index = 0; a0.textureType = .type2D; a0.access = .readOnly
            let a1 = MTLArgumentDescriptor(); a1.dataType = .sampler; a1.index = 1
            let a2 = MTLArgumentDescriptor(); a2.dataType = .float; a2.index = 2
            guard let enc = dev.makeArgumentEncoder(arguments: [a0, a1, a2]) else { throw Fail("no argument encoder from descriptors") }
            // a 2x2 texture, red, in a heap (useHeap makes it resident)
            let hd = MTLHeapDescriptor(); hd.size = 1 << 16; hd.storageMode = .private
            let td = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba8Unorm, width: 2, height: 2, mipmapped: false)
            td.usage = .shaderRead
            var heapNote = "no heap"
            var usedHeap: MTLHeap?
            var tex: MTLTexture
            if let heap = dev.makeHeap(descriptor: hd), let ht = heap.makeTexture(descriptor: { let d = td.copy() as! MTLTextureDescriptor; d.storageMode = .private; return d }()) {
                let stage = dev.makeTexture(descriptor: { let d = td.copy() as! MTLTextureDescriptor; d.storageMode = .shared; return d }())!
                let red = [UInt8](repeating: 0, count: 16).enumerated().map { $0.offset % 4 == 0 || $0.offset % 4 == 3 ? UInt8(255) : 0 }
                stage.replace(region: MTLRegionMake2D(0, 0, 2, 2), mipmapLevel: 0, withBytes: red, bytesPerRow: 8)
                let cb = dev.makeCommandQueue()!.makeCommandBuffer()!, bl = cb.makeBlitCommandEncoder()!
                bl.copy(from: stage, to: ht); bl.endEncoding()
                try await p2Run(cb)
                tex = ht; heapNote = "heap texture"
                usedHeap = heap
            } else {
                tex = dev.makeTexture(descriptor: { let d = td.copy() as! MTLTextureDescriptor; d.storageMode = .shared; return d }())!
                let red = [UInt8](repeating: 0, count: 16).enumerated().map { $0.offset % 4 == 0 || $0.offset % 4 == 3 ? UInt8(255) : 0 }
                tex.replace(region: MTLRegionMake2D(0, 0, 2, 2), mipmapLevel: 0, withBytes: red, bytesPerRow: 8)
            }
            let sd = MTLSamplerDescriptor(); sd.supportArgumentBuffers = true; sd.minFilter = .nearest; sd.magFilter = .nearest
            guard let smp = dev.makeSamplerState(descriptor: sd) else { throw Fail("no sampler") }
            let ab = dev.makeBuffer(length: max(enc.encodedLength, 16), options: .storageModeShared)!
            enc.setArgumentBuffer(ab, offset: 0)
            enc.setTexture(tex, index: 0); enc.setSamplerState(smp, index: 1)
            enc.constantData(at: 2).assumingMemoryBound(to: Float.self).pointee = 1
            // the pipeline: the fragment function with the material's function linked in
            let rd = MTLRenderPipelineDescriptor()
            rd.vertexFunction = try p2Fn(entry, "p29_vs"); rd.fragmentFunction = fs
            rd.colorAttachments[0].pixelFormat = .rgba8Unorm
            let lf = MTLLinkedFunctions(); lf.functions = [sf]; rd.fragmentLinkedFunctions = lf
            let pso: MTLRenderPipelineState
            do { pso = try await dev.makeRenderPipelineState(descriptor: rd) }
            catch { throw Fail("pipeline with fragmentLinkedFunctions refused: \((error as NSError).code) \((error as NSError).localizedDescription.prefix(300))") }
            let out = p2Tex(dev, 8, 8)
            let rp = MTLRenderPassDescriptor()
            rp.colorAttachments[0].texture = out; rp.colorAttachments[0].loadAction = .clear; rp.colorAttachments[0].storeAction = .store
            rp.colorAttachments[0].clearColor = MTLClearColor(red: 0, green: 0, blue: 1, alpha: 1)
            let cb = dev.makeCommandQueue()!.makeCommandBuffer()!, re = cb.makeRenderCommandEncoder(descriptor: rp)!
            re.setRenderPipelineState(pso); re.setFragmentBuffer(ab, offset: 0, index: 0)
            if let h = usedHeap { re.useHeap(h, stages: .fragment) } else { re.useResource(tex, usage: .read, stages: .fragment) }
            re.drawPrimitives(type: .triangle, vertexStart: 0, vertexCount: 3); re.endEncoding()
            try await p2Run(cb)
            let p = p2Px(out, 4, 4)
            // RGBA: the texture's red through the visible function, green from the function constant, alpha 1
            try expect(p == [255, 255, 0, 255], "pixel RGBA \(p) (want 255,255,0,255)")
            return "constants \(consts), encoder \(enc.encodedLength) B, \(heapNote), pixel RGBA \(p)"
        })
        #endif
        return c
    }
}
