#!/usr/bin/env node
/**
 * Generate web/threejs-shim.d.ts from web/threejs-shim.js exports + THREE namespace.
 * Run: node web/scripts/generate-shim-types.mjs           (write)
 *      node web/scripts/generate-shim-types.mjs --check   (fail if stale)
 */
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const webDir = path.resolve(__dirname, '..');
const shimPath = path.join(webDir, 'threejs-shim.js');
const outPath = path.join(webDir, 'threejs-shim.d.ts');

const src = fs.readFileSync(shimPath, 'utf8');

const exportRe = /^export (async )?(class|function|const) (\w+)/gm;
const exports = [];
let m;
while ((m = exportRe.exec(src)) !== null) {
    // `_`-prefixed exports are internal plumbing between web/ modules.
    if (m[3].startsWith('_')) continue;
    exports.push({ kind: m[2], name: m[3], async: !!m[1] });
}

const threeStart = src.indexOf('const THREE = {');
const threeEnd = src.indexOf('\n};', threeStart);
const threeBlock = src.slice(threeStart, threeEnd);
// Line comments go first: an entry after `// Tone mapping` would otherwise
// read as the token `//` and drop out of the namespace.
const threeInner = threeBlock.replace(/^const THREE = \{/, '').replace(/\/\/[^\n]*/g, '').replace(/\{[\s\S]*?\}/g, (m) => {
    // preserve nested inline class names
    const cls = m.match(/class\s+(\w+)/);
    return cls ? cls[1] : '';
});
const threeKeys = [];
for (const part of threeInner.split(',')) {
    // `Key: value` entries (the constants) name the key before the colon.
    const token = part.trim().split(/[\s:]+/)[0].replace(/^class\s+/, '');
    if (/^[A-Za-z_]\w*$/.test(token) && !threeKeys.includes(token)) threeKeys.push(token);
}

const exportNames = new Set(exports.map((e) => e.name));

/** Hand-maintained signatures for threers-specific APIs. */
const MANUAL = `
/** Wasm init — pass a wasm URL string or \`{ module_or_path }\` options object. */
export function initThreers(options?: ThreersInitOptions | string): Promise<void>;

export interface ThreersInitOptions {
    module_or_path?: string | URL | Request | Response | Promise<Response>;
    /** The wasm at \`module_or_path\` is gzipped (implied by a \`.gz\` URL); unpacked as it streams. */
    gzip?: boolean;
    /** A build with WebGL2's shaders translated ahead: the GLSL recording to install (default \`threers_glsl.bin\` beside the wasm), or \`false\` for none. */
    glsl?: string | URL | false;
}

/** three.js event listener shape, for \`dispose\` and friends. */
export interface ThreersEventTarget {
    addEventListener(type: string, listener: (event: { type: string; target: unknown }) => void): void;
    removeEventListener(type: string, listener: (event: { type: string; target: unknown }) => void): void;
    hasEventListener(type: string, listener: (event: { type: string; target: unknown }) => void): boolean;
    dispatchEvent(event: { type: string; [key: string]: unknown }): void;
}

/** threers parameters of \`WebGLRenderer.create\`, on top of three.js's. */
export interface ThreersRendererParameters {
    canvas?: HTMLCanvasElement | OffscreenCanvas;
    /** Default false; true is 4× MSAA. */
    antialias?: boolean;
    /** \`'auto'\` (default): WebGPU, else WebGL2 where the build has it. \`'webgl2'\` needs a \`WEBGL=1\` build. */
    backend?: 'auto' | 'webgpu' | 'webgl2';
    /** Build pipelines on first use; \`await compileAsync\` while a loading state shows. */
    lazy?: boolean;
    /** Bytes of new geometry one render uploads (see \`WebGLRenderer.uploadBudget\`). */
    uploadBudget?: number | null;
    /** With \`'auto'\`, retry on WebGL2 on a fresh copy of the canvas when WebGPU fails. Default true. */
    fallback?: boolean;
}

/** Marker for wasm-backed shim objects. */
export interface ThreersHandle {
    /** @internal wasm object handle */
    _w?: unknown;
}

export type ThreersColorInput = number | string | Color | { r: number; g: number; b: number };

/** A three.js uniform value threers can lay out: numbers and booleans as \`f32\`, the math types as their WGSL counterparts. */
export type ShaderUniformValue =
    | number | boolean | Color | Vector2 | Vector3 | Vector4 | Quaternion | Matrix3 | Matrix4
    | [number] | [number, number] | [number, number, number] | [number, number, number, number];

/**
 * three.js-style named uniforms. Laid out in the material's 64-float block,
 * read in WGSL as \`uniforms().name\`, and re-uploaded each render when a
 * \`.value\` changes. Other values (textures, \`null\`) are left out with a warning.
 */
export type ShaderUniforms = Record<string, { value: ShaderUniformValue | unknown }>;

export interface ShaderMaterialParameters {
    /** WGSL defining \`@fragment fn fs_main(in: VsOut) -> @location(0) vec4<f32>\`. */
    fragment?: string;
    /** Alias of \`fragment\`, for three.js code. Still WGSL. */
    fragmentShader?: string;
    /** WGSL defining \`@vertex fn vs_custom(in: VsIn, ...) -> VsOut\`. */
    vertex?: string;
    vertexShader?: string;
    /** Named uniforms (\`uniforms().name\`), or the raw block: up to 64 floats as \`u_data.data[i]\`. */
    uniforms?: ShaderUniforms | Float32Array | number[];
    storage0?: Float32Array | number[];
    storage1?: Float32Array | number[];
    storage2?: Float32Array | number[];
    /** threers: draw over the whole view behind the scene (see \`ShaderBackground\`). */
    background?: boolean;
    side?: number;
    transparent?: boolean;
    opacity?: number;
    depthWrite?: boolean;
    depthTest?: boolean;
    toneMapped?: boolean;
    /** Draw in the screen-space pass, with the opaque scene readable. */
    screenSpace?: boolean;
    alphaToCoverage?: boolean;
    /** Up to two volumes, \`u_vol0\` / \`u_vol1\`, sampled with \`u_vol_samp\` (linear; repeating when the first has \`wrapS = RepeatWrapping\`). */
    volumes?: (Data3DTexture | null)[];
    /** Up to four textures, \`u_tex0\`..\`u_tex3\`, sampled with \`u_samp\` (linear, repeating). Render-target textures work too. */
    textures?: (Texture | null)[];
    defines?: Record<string, unknown>;
}

/**
 * three.js \`ShaderMaterial\`, taking WGSL. The preamble gives the fragment
 * \`VsOut\`, \`frame\`, \`mesh\`, \`apply_tone_mapping\` / \`framebuffer_encode\`, and
 * the \`threers_*\` helpers (\`threers_hash13\`, \`threers_hash33\`,
 * \`threers_noise3\`, \`threers_fbm3\`, \`threers_blackbody\`, \`threers_view_ray\`,
 * \`threers_fullscreen_vertex\`).
 */
export class ShaderMaterial implements ThreersHandle {
    _w?: unknown;
    constructor(parameters?: ShaderMaterialParameters | string);
    readonly isShaderMaterial: true;
    uniforms: ShaderUniforms | Float32Array | number[];
    vertexShader: string;
    fragmentShader: string;
    defines: Record<string, unknown>;
    transparent: boolean;
    side: number;
    opacity: number;
    toneMapped: boolean;
    depthWrite: boolean;
    depthTest: boolean;
    visible: boolean;
    needsUpdate: boolean;
    /** The WGSL generated for the named uniforms (empty without any). */
    readonly uniformsWgsl: string;
    /** The uniform block as the next frame uploads it: 64 floats. */
    uniformData(): Float32Array;
    /** Compile-check the WGSL; the error, or \`null\`. Always \`null\` in a browser (no WGSL compiler in the wasm build): use \`validateAsync\` there. */
    validate(): string | null;
    /** Compile-check with the browser's own WGSL compiler, on a device of its own; the error against your lines (\`fragment line 12, column 9: …\`), or \`null\`. \`validate()\` where there is no WebGPU. */
    validateAsync(): Promise<string | null>;
    /** Bind a texture as \`u_tex{slot}\`; \`null\` unbinds it. */
    setTexture(slot: 0 | 1 | 2 | 3, texture: Texture | null): this;
    static validationAvailable(): boolean;
    /** Replace the raw uniform block. */
    setUniforms(values: Float32Array | number[]): this;
    /** Float \`index\` of the raw block, or the floats from \`index\` on. */
    setUniform(index: number, value: number | Float32Array | number[]): this;
    setStorage(slot: 0 | 1 | 2, values: Float32Array | number[]): this;
    setStorageRange(slot: 0 | 1 | 2, offset: number, values: Float32Array | number[]): this;
    setVolume(slot: 0 | 1, texture: Data3DTexture | null): this;
    clone(): this;
    dispose(): void;
    [key: string]: any;
}

/** three.js \`RawShaderMaterial\`: the same as \`ShaderMaterial\` here. */
export class RawShaderMaterial extends ShaderMaterial {}

/**
 * threers: a \`ShaderMaterial\` drawn over the whole view, behind every other
 * object. \`threers_view_ray(in.world_pos)\` is the pixel's camera ray and
 * \`in.uv\` its screen position, (0, 0) bottom left.
 */
export interface ShaderBackgroundParameters extends ShaderMaterialParameters {
    /** Draw at this fraction of the drawing buffer's size (0 < r < 1) into a half-float target, then scale it up: a ray-marched background at a quarter of the pixels. Default 1. */
    resolution?: number;
}

export class ShaderBackground extends Mesh {
    constructor(materialOrParameters?: ShaderMaterial | ShaderBackgroundParameters);
    readonly isShaderBackground: true;
    /** What this mesh draws: the background material, or its upscale when \`resolution\` < 1. */
    material: ShaderMaterial;
    /** The material the background is drawn with. */
    readonly backgroundMaterial: ShaderMaterial;
    readonly resolution: number;
}

// ---- Math (mirrors three.js; backed by wasm) ----

export class Color {
    r: number;
    g: number;
    b: number;
    constructor(color?: ThreersColorInput);
    set(color: ThreersColorInput): this;
    getHex(): number;
    copy(c: Color): this;
}

export class Vector2 {
    x: number;
    y: number;
    constructor(x?: number, y?: number);
    set(x: number, y: number): this;
    copy(v: Vector2): this;
}

export class Vector3 {
    x: number;
    y: number;
    z: number;
    readonly isVector3: true;
    constructor(x?: number, y?: number, z?: number);
    set(x: number, y?: number, z?: number): this;
    setScalar(s: number): this;
    copy(v: Vector3): this;
    clone(): Vector3;
    add(v: Vector3): this;
    addScalar(s: number): this;
    addScaledVector(v: Vector3, s: number): this;
    addVectors(a: Vector3, b: Vector3): this;
    sub(v: Vector3): this;
    subVectors(a: Vector3, b: Vector3): this;
    multiply(v: Vector3): this;
    multiplyScalar(s: number): this;
    divideScalar(s: number): this;
    negate(): this;
    dot(v: Vector3): number;
    cross(v: Vector3): this;
    crossVectors(a: Vector3, b: Vector3): this;
    length(): number;
    lengthSq(): number;
    manhattanLength(): number;
    normalize(): this;
    setLength(l: number): this;
    lerp(v: Vector3, t: number): this;
    distanceTo(v: Vector3): number;
    distanceToSquared(v: Vector3): number;
    angleTo(v: Vector3): number;
    reflect(normal: Vector3): this;
    applyQuaternion(q: Quaternion): this;
    applyMatrix4(m: { elements: ArrayLike<number> }): this;
    transformDirection(m: { elements: ArrayLike<number> }): this;
    equals(v: Vector3): boolean;
    fromArray(array: ArrayLike<number>, offset?: number): this;
    toArray(array?: number[], offset?: number): number[];
}

export class Euler {
    x: number;
    y: number;
    z: number;
    order: string;
    constructor(x?: number, y?: number, z?: number, order?: string);
}

export class Quaternion {
    x: number;
    y: number;
    z: number;
    w: number;
    constructor(x?: number, y?: number, z?: number, w?: number);
    setFromEuler(e: Euler): this;
}

// ---- Scene graph ----

export class Scene implements ThreersHandle {
    _w?: unknown;
    children: unknown[];
    background: Color | ThreersColorInput | null;
    fog: Fog | FogExp2 | null;
    environment: CubeTexture | Texture | null;
    constructor();
    add(...object: unknown[]): this;
    remove(...object: unknown[]): this;
}

export class Group implements ThreersHandle {
    _w?: unknown;
    position: Vector3;
    rotation: Euler;
    scale: Vector3;
    constructor();
    add(child: unknown): this;
}

export class Mesh implements ThreersHandle {
    _w?: unknown;
    geometry: BufferGeometry | unknown;
    material: Material | Material[] | unknown;
    position: Vector3;
    rotation: Euler;
    quaternion: Quaternion;
    scale: Vector3;
    visible: boolean;
    morphTargetInfluences: number[];
    /** three.js draw order within a transparency class. */
    renderOrder: number;
    /** threers: under \`renderer.uploadBudget\`, higher goes first (then in view, then scene order). Default 0. */
    uploadPriority: number;
    constructor(geometry: unknown, material: unknown);
    raycast(raycaster: Raycaster, intersects: unknown[]): void;
    updateMorphTargets(): void;
}

export class PerspectiveCamera implements ThreersHandle {
    _w?: unknown;
    position: Vector3;
    aspect: number;
    near: number;
    far: number;
    fov: number;
    constructor(fov: number, aspect: number, near?: number, far?: number);
    lookAt(x: number, y: number, z: number): this;
    lookAt(v: Vector3): this;
    updateProjectionMatrix(): void;
    setFocalLength(focalLength: number): void;
    getFocalLength(): number;
    /** threers: a physical camera's f-number (default 8). Changes nothing by itself. */
    fStop: number;
    /** threers: shutter time in seconds (default 1/60). */
    shutterSpeed: number;
    /** threers: sensor ISO (default 100). */
    iso: number;
    /** threers: the exposure value at ISO 100 of \`fStop\`, \`shutterSpeed\` and \`iso\`. */
    getEv100(): number;
    /** threers: scene luminance (cd/m²) to the image's linear value, 1 where the sensor saturates. */
    getExposure(): number;
    /** threers: focal length / 2N, in millimetres. */
    getApertureRadius(): number;
}

export class OrthographicCamera implements ThreersHandle {
    _w?: unknown;
    position: Vector3;
    near: number;
    far: number;
    constructor(left: number, right: number, top: number, bottom: number, near?: number, far?: number);
    lookAt(x: number, y: number, z: number): this;
}

// ---- XR (three.js \`renderer.xr\`, over threers' WebXR session) ----

/** three.js \`WebXRManager\`: both eyes drawn into a headset by the wasm \`WebXr\`. */
export class WebXRManager {
    enabled: boolean;
    isPresenting: boolean;
    cameraAutoUpdate: boolean;
    /** Opens a session (call from a click) and presents into it. */
    start(mode?: 'immersive-vr' | 'immersive-ar', init?: { requiredFeatures?: string[]; optionalFeatures?: string[] }): Promise<any>;
    setSession(session: any | null): Promise<any>;
    getSession(): any | null;
    getReferenceSpace(): any | null;
    /** Before a session starts; default \`'local-floor'\`. */
    setReferenceSpaceType(type: 'viewer' | 'local' | 'local-floor' | 'bounded-floor' | 'unbounded'): void;
    setFramebufferScaleFactor(scale: number): void;
    getEnvironmentBlendMode(): 'opaque' | 'alpha-blend' | undefined;
    getFrame(): any | null;
    getCamera(): ArrayCamera;
    getController(index: number): Group;
    getControllerGrip(index: number): Group;
    /** \`joints[name]\` per WebXR joint name, each with \`jointRadius\`. */
    getHand(index: number): Group & { joints: Record<string, Group & { jointRadius?: number }> };
    addEventListener(type: 'sessionstart' | 'sessionend', listener: (event: { type: string }) => void): void;
    removeEventListener(type: string, listener: (event: any) => void): void;
}

/** @see three.js \`VRButton\`: says "VR NOT SUPPORTED" without WebXR or the \`xr\` feature. */
export class VRButton {
    static createButton(renderer: WebGLRenderer, init?: { requiredFeatures?: string[]; optionalFeatures?: string[] }): HTMLButtonElement;
}

/** @see three.js \`ARButton\`: says "AR NOT SUPPORTED" without WebXR or the \`xr\` feature. */
export class ARButton {
    static createButton(renderer: WebGLRenderer, init?: { requiredFeatures?: string[]; optionalFeatures?: string[] }): HTMLButtonElement;
}

/** threers extension: a candle (wax, wick, flame, light), flickered on the renderer's clock. Sizes in metres; \`realistic\` draws a volumetric flame. */
export class Candle extends Object3D {
    constructor(options?: { realistic?: boolean; height?: number; radius?: number; wax?: number | Color; flameHeight?: number; intensity?: number; steps?: number; seed?: number; castShadow?: boolean });
    readonly isCandle: true;
    readonly realistic: boolean;
}

// ---- Renderer (async factory — threers-specific) ----

export class WebGLRenderer implements ThreersHandle {
    _w?: unknown;
    domElement: HTMLCanvasElement;
    shadowMap: { enabled: boolean; type: number };
    /** three.js \`toneMapping\` (\`THREE.ACESFilmicToneMapping\` and the rest): applied by built-in materials and by a ShaderMaterial ending in \`framebuffer_encode(apply_tone_mapping(c))\`. */
    toneMapping: number;
    toneMappingExposure: number;
    /** three.js \`renderer.xr\` (needs a wasm build with the \`xr\` feature). */
    xr: WebXRManager;
    /** \`callback(time, frame)\` each display frame, or each headset frame while presenting; null stops it. */
    setAnimationLoop(callback: ((time: number, frame?: any) => void) | null): void;
    /** @deprecated use WebGLRenderer.create(canvas) */
    private constructor();
    /** three.js \`new WebGLRenderer(parameters)\`; \`antialias\` (default false) turns on 4× MSAA. The canvas may be an \`OffscreenCanvas\` (in a worker). */
    static create(canvas: HTMLCanvasElement | OffscreenCanvas, parameters?: ThreersRendererParameters): Promise<WebGLRenderer>;
    static create(parameters: ThreersRendererParameters & { canvas: HTMLCanvasElement | OffscreenCanvas }): Promise<WebGLRenderer>;
    /** The backend this renderer got. On \`'gl'\` (WebGL2) the compute-backed effects are off. */
    readonly backend: 'webgpu' | 'gl' | string;
    /** Whether compute passes run (false on WebGL2). */
    readonly supportsCompute: boolean;
    /** MSAA samples on the canvas pass: 1 or 4. Any value above 1 sets 4. */
    msaa: number;
    /** threers: one antialiasing setting — \`'off'\`, \`'fast'\` (4× MSAA) or \`'high'\` (4× MSAA and temporal AA); changeable at any time. */
    antialiasLevel: 'off' | 'fast' | 'high';
    /** Bytes of new geometry one render uploads; null (default) is no limit. Past it a new mesh waits for a later render. */
    uploadBudget: number | null;
    /** New meshes the last render left for a later one under \`uploadBudget\`: keep rendering while above 0. */
    readonly deferredUploads: number;
    /** What is on the GPU now. */
    readonly info: { memory: { geometries: number; geometryBytes: number; textures: number; bufferPool: { bytes: number; reused: number } }; render: { frame: number; /** GPU ms of the main pass, on the GPU's clock, a few frames old; null on WebGL2 or before the first lands. */ gpuMs: number | null; /** The same for the shadow passes (null when none drew). */ shadowGpuMs: number | null }; programs: null; autoReset: boolean; reset(): void };
    /** Bytes of buffers from replaced or disposed geometry kept for reuse (default 64 MiB); 0 frees them outright. The pool is the device's, shared by its renderers while \`shareGeometry\` is on. */
    bufferPoolBytes: number;
    /** Share geometry uploads (buffers, uv sets, morph targets, skinning, the buffer pool) with the other renderers on this device, so each geometry is uploaded once for all of them (default true). */
    shareGeometry: boolean;
    /** Build every pipeline the scene needs and upload its geometry and textures, off screen. */
    compile(scene: Scene, camera: PerspectiveCamera | OrthographicCamera): Set<unknown>;
    /** \`compile\`, plus a lazy renderer's built-in pipelines, with validation awaited. */
    compileAsync(scene: Scene, camera: PerspectiveCamera | OrthographicCamera): Promise<Set<unknown>>;
    /** Stop the animation loop and free the renderer. */
    dispose(): void;
    /** CSS pixels; the drawing buffer becomes \`floor(size × pixelRatio)\`. Resets the viewport. */
    setSize(width: number, height: number, updateStyle?: boolean): void;
    /** Size in CSS pixels. */
    getSize(target?: Vector2): Vector2;
    setPixelRatio(value: number): void;
    getPixelRatio(): number;
    /** Drawing-buffer size in device pixels. */
    getDrawingBufferSize(target?: Vector2): Vector2;
    setDrawingBufferSize(width: number, height: number, pixelRatio: number): void;
    /** Bottom-left origin, CSS pixels (scaled by the pixel ratio). */
    setViewport(x: number | Vector4, y?: number, width?: number, height?: number): void;
    getViewport(target?: Vector4): Vector4;
    setScissor(x: number | Vector4, y?: number, width?: number, height?: number): void;
    getScissor(target?: Vector4): Vector4;
    setScissorTest(enabled: boolean): void;
    getScissorTest(): boolean;
    /** Default true. Off, \`render\` keeps the colour already there (depth is still cleared). */
    autoClear: boolean;
    /** three.js: honour each material's \`clippingPlanes\` (default false). */
    localClippingEnabled: boolean;
    /** World-space planes that clip every object. threers clips one plane per object. */
    clippingPlanes: Plane[];
    /** What \`clear()\` fills with, and the background when \`scene.background\` is null. */
    setClearColor(color: ThreersColorInput, alpha?: number): void;
    getClearColor(target?: Color): Color;
    setClearAlpha(alpha: number): void;
    getClearAlpha(): number;
    /** Fill with the clear colour — inside the scissor while the scissor test is on. */
    clear(color?: boolean, depth?: boolean, stencil?: boolean): void;
    clearColor(): void;
    clearDepth(): void;
    clearStencil(): void;
    render(scene: Scene, camera: PerspectiveCamera | OrthographicCamera): void;
    /** Attach a caption overlay drawn by every \`render()\`; \`null\` detaches. */
    setCaptions(overlay: CaptionOverlay | null): this;
    /** Playback clock in seconds that selects which cue \`render()\` draws. */
    captionTime: number;
    setRenderTarget(target: WebGLRenderTarget | null): void;
    getRenderTarget(): WebGLRenderTarget | null;
    applyPostFx(
        inputRT: WebGLRenderTarget,
        effectKind: number,
        time?: number,
        p2?: [number, number, number, number],
        additive?: boolean,
        depthRT?: WebGLRenderTarget | null,
        normalRT?: WebGLRenderTarget | null,
        cam?: unknown,
        p3?: [number, number, number, number],
    ): void;
    /** RGBA rows; a \`HalfFloatType\` target reads back as half floats (\`Uint16Array\`). */
    readRenderTargetPixels(
        target: WebGLRenderTarget,
        x: number,
        y: number,
        width: number,
        height: number,
        buffer?: Uint8Array | Uint16Array,
    ): Promise<Uint8Array | Uint16Array | void>;
}

export type WebGPURenderer = WebGLRenderer;

// ---- Subtitles / captions (threers-specific) ----

/** Look of burned-in / on-screen captions. Colors take \`'#rrggbb'\`, \`'#rrggbbaa'\`, \`0xRRGGBB\`, or \`[r,g,b,a]\` bytes. */
export interface CaptionStyleOptions {
    fontSize?: number;
    color?: string | number | [number, number, number, number?];
    outlineColor?: string | number | [number, number, number, number?];
    outlineWidth?: number;
    background?: string | number | [number, number, number, number?];
    shadowColor?: string | number | [number, number, number, number?];
    shadowOffset?: [number, number];
    margin?: number;
    padding?: number;
    lineHeight?: number;
    maxWidth?: number;
    align?: 'left' | 'center' | 'right';
    anchor?: 'top' | 'middle' | 'bottom';
}

/** A subtitle / caption track: cues with start and end times. */
export class SVGRenderer implements ThreersHandle {
    _w?: unknown;
    /** The live \`<svg>\` element. Append it to the page to turn the renderer on. */
    domElement: SVGSVGElement | null;
    /** Replace the previous frame instead of appending to it. Default \`true\`. */
    autoClear: boolean;
    /** Counts from the last \`render\`. \`faces\` is the number of \`<path>\` elements. */
    info: { render: { vertices: number; faces: number } };
    constructor();
    /** Draw into \`domElement\`, and return the same markup. */
    render(scene: Scene, camera: PerspectiveCamera | OrthographicCamera): string;
    /** The document as markup, without touching the DOM. */
    renderToString(scene: Scene, camera: PerspectiveCamera | OrthographicCamera): string;
    /** Resize the canvas. Options set beforehand are kept. */
    setSize(width: number, height: number): void;
    /** Empty \`domElement\`. */
    clear(): void;
    /** Background colour, overriding \`scene.background\`. */
    setClearColor(color: ThreersColorInput, alpha?: number): void;
    /** Decimal places kept on coordinates. \`null\` restores the default. */
    setPrecision(precision: number | null): void;
    /** \`'low'\` drops the curves and the seam hairline — most of the file size. */
    setQuality(quality: 'high' | 'low'): void;
    /** No-op: an SVG has no pixels to scale. */
    setPixelRatio(ratio: number): void;
    /** 0 lit (default), 1 flat material colour, 2 wireframe. */
    setShading(mode: 0 | 1 | 2): void;
    /** three.js constants: 0 NoToneMapping, 1 Linear, 4 ACESFilmic. */
    setToneMapping(mode: number, exposure?: number): void;
    /** Draw the background rect at all. Off gives a transparent document. */
    setBackground(on: boolean): void;
    setCullBackfaces(on: boolean): void;
    /** Hairline per face, in pixels, hiding SVG's anti-aliasing seams. */
    setSeamStroke(px: number): void;
    /** Bend edges onto the real surface past this pixel error. 0 disables. */
    setCurveTolerance(px: number): void;
    /** Split faces too deep for one depth to sort. 0 disables. */
    setDepthSplit(tolerance: number): void;
    setSort(on: boolean): void;
}

export class CaptionTrack implements ThreersHandle {
    _w?: unknown;
    constructor(wrapped?: unknown);
    /** Parse SubRip or WebVTT, sniffing the \`WEBVTT\` magic. */
    static parse(text: string): CaptionTrack;
    static parseSrt(text: string): CaptionTrack;
    static parseVtt(text: string): CaptionTrack;
    addCue(start: number, end: number, text: string): this;
    setLanguage(language: string): this;
    setLabel(label: string): this;
    shift(seconds: number): this;
    readonly length: number;
    readonly duration: number;
    textAt(time: number): string;
    toSrt(): string;
    toVtt(): string;
    /** Object URL of this track as WebVTT, for a \`<track src>\`. Revoke when done. */
    toTrackUrl(): string;
}

/** Draws a \`CaptionTrack\` over the rendered frame. */
export class CaptionOverlay implements ThreersHandle {
    _w?: unknown;
    constructor(track: CaptionTrack, style?: CaptionStyleOptions);
    setTrack(track: CaptionTrack): this;
    setStyle(style: CaptionStyleOptions): this;
    /** Use a TrueType face instead of the built-in bitmap one. */
    setFont(ttf: ArrayBuffer | Uint8Array): this;
    /** Rescale the style with the frame height, treating it as authored for 1080p. */
    setAutoScale(enabled?: boolean): this;
    setSize(width: number, height: number): this;
    /** Rasterize for \`time\` seconds if the cue changed; returns whether it did. */
    update(time: number): boolean;
    readonly visible: boolean;
    /** RGBA8 overlay pixels, transparent where there is no caption. */
    rgba(): Uint8Array;
}

export class WebGLRenderTarget implements ThreersHandle {
    _w?: unknown;
    width: number;
    height: number;
    texture: Texture;
    depthBuffer: boolean;
    stencilBuffer: boolean;
    type: number;
    constructor(width?: number, height?: number, options?: WebGLRenderTargetOptions);
    setSize(width: number, height: number): void;
    clone(): WebGLRenderTarget;
    dispose(): void;
}

export interface WebGLRenderTargetOptions {
    type?: number;
    depthBuffer?: boolean;
    stencilBuffer?: boolean;
}

// ---- Controls ----

export class OrbitControls {
    constructor(camera: PerspectiveCamera, domElement?: HTMLElement | null);
    /** Whether the controls respond to input (three.js \`enabled\`). */
    enabled: boolean;
    target: Vector3;
    enableDamping: boolean;
    dampingFactor: number;
    autoRotate: boolean;
    autoRotateSpeed: number;
    minDistance: number;
    maxDistance: number;
    enableZoom: boolean;
    enableRotate: boolean;
    enablePan: boolean;
    /** Pan in the screen plane (default) or over the plane orthogonal to \`camera.up\`. */
    screenSpacePanning: boolean;
    mouseButtons: { LEFT: number; MIDDLE: number; RIGHT: number };
    touches: { ONE: number; TWO: number };
    addEventListener(type: 'start' | 'change' | 'end', listener: (event: { type: string; target: OrbitControls }) => void): void;
    removeEventListener(type: 'start' | 'change' | 'end', listener: (event: { type: string; target: OrbitControls }) => void): void;
    dispatchEvent(event: { type: string }): void;
    update(
        dx?: number,
        dy?: number,
        wheel?: number,
        rotating?: boolean,
        panning?: boolean,
    ): boolean;
}

/** three.js r165 \`FlyControls\` (the move state and \`update\` run in Rust). */
export class FlyControls extends EventDispatcher {
    constructor(object: Object3D, domElement?: HTMLElement);
    object: Object3D;
    domElement: HTMLElement | undefined;
    enabled: boolean;
    movementSpeed: number;
    rollSpeed: number;
    dragToLook: boolean;
    autoForward: boolean;
    readonly movementSpeedMultiplier: number;
    readonly status: number;
    moveState: {
        up: number; down: number; left: number; right: number; forward: number; back: number;
        pitchUp: number; pitchDown: number; yawLeft: number; yawRight: number; rollLeft: number; rollRight: number;
    };
    moveVector: Vector3;
    rotationVector: Vector3;
    update(delta: number): void;
    updateMovementVector(): void;
    updateRotationVector(): void;
    getContainerDimensions(): { size: [number, number]; offset: [number, number] };
    dispose(): void;
}

/** three.js r165 \`MapControls\`: OrbitControls panning with the left button over the ground. */
export class MapControls extends OrbitControls {}

/** three.js r165 \`TransformControlsGizmo\`: \`gizmo\` / \`picker\` / \`helper\` groups per mode. */
export class TransformControlsGizmo extends Object3D {
    readonly isTransformControlsGizmo: true;
    gizmo: { translate: Object3D; rotate: Object3D; scale: Object3D };
    picker: { translate: Object3D; rotate: Object3D; scale: Object3D };
    helper: { translate: Object3D; rotate: Object3D; scale: Object3D };
}
/** three.js r165 \`TransformControlsPlane\`: the invisible drag plane. */
export class TransformControlsPlane extends Mesh {
    readonly isTransformControlsPlane: true;
}
/**
 * three.js r165 \`TransformControls\`: an Object3D to add to the scene (the
 * gizmo is its child); the gizmo and drag math run in Rust.
 */
export class TransformControls extends Object3D {
    constructor(camera: Camera, domElement?: HTMLElement);
    readonly isTransformControls: true;
    domElement: HTMLElement | null;
    camera: Camera;
    object: Object3D | undefined;
    enabled: boolean;
    axis: string | null;
    mode: 'translate' | 'rotate' | 'scale';
    translationSnap: number | null;
    rotationSnap: number | null;
    scaleSnap: number | null;
    space: 'world' | 'local';
    size: number;
    dragging: boolean;
    showX: boolean;
    showY: boolean;
    showZ: boolean;
    rotationAngle: number;
    worldPosition: Vector3;
    worldPositionStart: Vector3;
    worldQuaternion: Quaternion;
    worldQuaternionStart: Quaternion;
    cameraPosition: Vector3;
    cameraQuaternion: Quaternion;
    pointStart: Vector3;
    pointEnd: Vector3;
    rotationAxis: Vector3;
    eye: Vector3;
    _gizmo: TransformControlsGizmo;
    _plane: TransformControlsPlane;
    attach(object: Object3D): this;
    detach(): this;
    reset(): void;
    getRaycaster(): Raycaster;
    /** r169's spelling; in r165 the control itself is the scene object. */
    getHelper(): this;
    getMode(): 'translate' | 'rotate' | 'scale';
    setMode(mode: 'translate' | 'rotate' | 'scale'): void;
    setTranslationSnap(snap: number | null): void;
    setRotationSnap(snap: number | null): void;
    setScaleSnap(snap: number | null): void;
    setSize(size: number): void;
    setSpace(space: 'world' | 'local'): void;
    pointerHover(pointer: { x: number; y: number; button: number } | null): void;
    pointerDown(pointer: { x: number; y: number; button: number } | null): void;
    pointerMove(pointer: { x: number; y: number; button: number } | null): void;
    pointerUp(pointer: { x: number; y: number; button: number } | null): void;
    dispose(): void;
}

/** An image's visibility amplitude (what an interferometer samples): \`|V| / |V(0)|\`
 *  on a \`size × size\` grid, zero frequency at its centre; cell \`k\` from it is
 *  \`k / size\` cycles a pixel. */
export function imageVisibility(
    values: ArrayLike<number>,
    width: number,
    height: number,
): { size: number; amplitude: Float32Array };

/** Speed remapping: \`'linear' | 'smooth' | 'smoother' | 'inOut' | easing name\`. */
export function speedRamp(
    kind: string | ((t: number) => number) | null | undefined,
    t: number,
    opts?: { easeIn?: number; easeOut?: number },
): number;

export class CameraPath {
    points: Vector3[];
    kind: string;
    interest: Vector3[];
    lookAhead: number;
    fixedTarget: Vector3 | null;
    ramp: string;
    fov: number | null;
    totalLength: number;
    constructor(opts?: {
        points?: Array<Vector3 | number[] | { x: number; y: number; z: number }>;
        kind?: string;
        interest?: Array<Vector3 | number[] | { x: number; y: number; z: number }>;
        interestKind?: string;
        lookAhead?: number;
        fixedTarget?: Vector3 | number[] | { x: number; y: number; z: number } | null;
        ramp?: string;
        rampOpts?: { easeIn?: number; easeOut?: number };
        fov?: number | null;
    });
    static catmullRom(points: any[], opts?: object): CameraPath;
    static bezier(points: any[], opts?: object): CameraPath;
    static linear(points: any[], opts?: object): CameraPath;
    withInterest(points: any[], kind?: string): this;
    withRamp(ramp: string, rampOpts?: object): this;
    withFixedTarget(target: any): this;
    rebuildArcLength(): this;
    sampleEye(t: number): Vector3;
    sampleTarget(t: number): Vector3;
}

/** Additive cinematic helper — does not replace OrbitControls / AnimationMixer. */
export class CameraAnimator {
    camera: PerspectiveCamera;
    readonly isActive: boolean;
    constructor(camera: PerspectiveCamera);
    stop(): this;
    flyTo(opts?: {
        position?: any; target?: any; fov?: number; duration?: number;
        easing?: string; ramp?: string; easeIn?: number; easeOut?: number;
    }): this;
    orbitBy(opts?: {
        azimuth?: number; elevation?: number; radiusDelta?: number;
        duration?: number; easing?: string; ramp?: string; easeIn?: number; easeOut?: number; fov?: number;
    }): this;
    lookAt(opts?: {
        target?: any; duration?: number; holdEye?: boolean;
        easing?: string; ramp?: string; easeIn?: number; easeOut?: number;
    }): this;
    setFov(opts?: {
        fov?: number; duration?: number;
        easing?: string; ramp?: string; easeIn?: number; easeOut?: number;
    }): this;
    vertigo(opts?: {
        targetFov?: number; duration?: number;
        easing?: string; ramp?: string; easeIn?: number; easeOut?: number;
    }): this;
    followPath(opts?: {
        path?: CameraPath | object; duration?: number;
        ramp?: string; easeIn?: number; easeOut?: number;
    }): this;
    update(dt: number): boolean;
}

export class ShotTimeline {
    shots: any[];
    time: number;
    looping: boolean;
    constructor();
    push(shot: object): number;
    hold(name: string, opts?: object): number;
    fly(name: string, opts?: object): number;
    path(name: string, opts?: object): number;
    duration(): number;
    seek(time: number): this;
    update(dt: number): this;
    sample(): { position: Vector3; target: Vector3; fov: number; shotIndex: number; shotName: string };
    apply(camera: PerspectiveCamera): { position: Vector3; target: Vector3; fov: number; shotIndex: number; shotName: string };
}

export class TrackModifier {
    static noise(opts?: { amplitude?: number; frequency?: number; seed?: number }): object;
    static cycles(opts?: { before?: number; after?: number }): object;
    static stepped(opts?: { stepSize?: number }): object;
    static limit(opts?: { min?: number; max?: number }): object;
    static remapTime(modifiers: any[] | undefined, t: number, track: any): number;
    static applyValue(modifiers: any[] | undefined, values: Float32Array, t: number): Float32Array;
}

export class Tween {
    constructor(from: any, to: any, duration?: number);
    setEasing(e: string | ((t: number) => number)): this;
    setDelay(d: number): this;
    setRepeat(n: number, yoyo?: boolean): this;
    value(): any;
    isFinished(): boolean;
    update(dt: number): any;
    onUpdate: ((v: any, e: number) => void) | null;
    onComplete: ((v: any) => void) | null;
}

export class Spring {
    value: any;
    velocity: any;
    target: any;
    angularFrequency: number;
    dampingRatio: number;
    restThreshold: number;
    constructor(value: any, angularFrequency?: number, dampingRatio?: number);
    static criticallyDamped(value: any, frequency?: number): Spring;
    setTarget(t: any): this;
    isSettled(): boolean;
    update(dt: number): any;
}

export class Timeline {
    tracks: any[];
    markers: Array<{ time: number; name: string; data?: any }>;
    time: number;
    duration: number;
    speed: number;
    playing: boolean;
    repeat: number;
    constructor();
    add(start: number, duration: number, easing?: string): number;
    then(duration: number, easing?: string): number;
    addMarker(time: number, name: string, data?: any): this;
    setTimeRemap(fnOrSamples: ((t: number) => number) | Array<{ t: number; v: number }> | null): this;
    update(dt: number): this;
    seek(time: number): this;
    progressOf(id: number): number;
    valueOf(id: number, from: any, to: any): any;
    markerAt(time?: number): { time: number; name: string; data?: any } | null;
}

export class ObjectSpring {
    object: any;
    spring: Spring;
    constructor(object: any, opts?: { frequency?: number; damping?: number; property?: string });
    setTarget(target: any): this;
    update(dt: number): any;
}

export class PoseBlend {
    target: any;
    duration: number;
    state: string;
    constructor(target: any, duration?: number);
    goLimp(): this;
    getUp(): this;
    update(dt: number, animated: any, simulated: any): string;
}

export class PropertyBinding {
    path: string;
    rootNode: any;
    node: any;
    constructor(rootNode: any, path: string, parsedPath?: object);
    static parseTrackName(trackName: string): object;
    static findNode(root: any, nodeName: string): any;
    bind(): void;
    unbind(): void;
    getValue(buffer: Float32Array | number[], offset?: number): void;
    setValue(buffer: Float32Array | number[], offset?: number): void;
}

export class PropertyMixer {
    binding: PropertyBinding;
    typeName: string;
    valueSize: number;
    constructor(binding: PropertyBinding, typeName: string, valueSize: number);
    accumulate(offset: number, weight: number): void;
    accumulateAdditive(offset: number, weight: number): void;
    apply(accuIndex?: number): void;
    saveOriginalState(): void;
    restoreOriginalState(): void;
}

export class TrackballControls {
    domElement: HTMLElement | null;
    enabled: boolean;
    constructor(camera: PerspectiveCamera, domElement?: HTMLElement | null);
    update(
        dx?: number,
        dy?: number,
        wheel?: number,
        rotating?: boolean,
        panning?: boolean,
    ): void;
    dispose(): void;
}

export class FirstPersonControls {
    domElement: HTMLElement | null;
    enabled: boolean;
    constructor(camera: PerspectiveCamera, domElement?: HTMLElement | null);
    update(dx?: number, dy?: number, dt?: number, rotating?: boolean): void;
}

export class DragControls implements ThreersHandle {
    _w?: unknown;
    objects: unknown[];
    camera: PerspectiveCamera;
    domElement: HTMLElement | null;
    enabled: boolean;
    constructor(objects: unknown[], camera: PerspectiveCamera, domElement?: HTMLElement | null);
    addEventListener(type: string, listener: (event: { type: string; object?: unknown }) => void): void;
    removeEventListener(type: string, listener: (event: { type: string; object?: unknown }) => void): void;
    dispose(): void;
    update(): void;
}

// ---- Post-processing ----

export class EffectComposer {
    renderer: WebGLRenderer;
    passes: Pass[];
    renderToScreen: boolean;
    renderTarget1: WebGLRenderTarget;
    renderTarget2: WebGLRenderTarget;
    writeBuffer: WebGLRenderTarget;
    readBuffer: WebGLRenderTarget;
    constructor(renderer: WebGLRenderer, renderTarget?: WebGLRenderTarget);
    addPass(pass: Pass): void;
    insertPass(pass: Pass, index: number): void;
    removePass(pass: Pass): void;
    setSize(width: number, height: number): void;
    setPixelRatio(ratio: number): void;
    render(deltaTime?: number): Promise<void>;
    dispose(): void;
}

export interface Pass {
    enabled: boolean;
    needsSwap: boolean;
    renderToScreen: boolean;
    render?(
        renderer: WebGLRenderer,
        writeBuffer: WebGLRenderTarget,
        readBuffer: WebGLRenderTarget,
        deltaTime?: number,
    ): void | Promise<void>;
    setSize?(width: number, height: number): void;
}

export class RenderPass implements Pass {
    scene: Scene;
    camera: PerspectiveCamera | OrthographicCamera;
    enabled: boolean;
    needsSwap: boolean;
    renderToScreen: boolean;
    clear: boolean;
    constructor(scene: Scene, camera: PerspectiveCamera | OrthographicCamera);
    render(
        renderer: WebGLRenderer,
        writeBuffer: WebGLRenderTarget,
        readBuffer: WebGLRenderTarget,
    ): void;
}

export class ShaderPass implements Pass {
    enabled: boolean;
    needsSwap: boolean;
    renderToScreen: boolean;
    uniforms: Record<string, { value: unknown }>;
    constructor(shader: { uniforms?: Record<string, { value: unknown }> }, textureID?: string);
    render(
        renderer: WebGLRenderer,
        writeBuffer: WebGLRenderTarget,
        readBuffer: WebGLRenderTarget,
    ): void;
}

/** three.js \`FXAAPass()\` (r172): \`ShaderPass(FXAAShader)\` whose \`resolution\` follows \`setSize\`. */
export class FXAAPass extends ShaderPass {
    constructor();
    setSize(width: number, height: number): void;
}

export class GlitchPass implements Pass {
    enabled: boolean;
    needsSwap: boolean;
    renderToScreen: boolean;
    goWild: boolean;
    constructor(dtSize?: number);
    render(
        renderer: WebGLRenderer,
        writeBuffer: WebGLRenderTarget,
        readBuffer: WebGLRenderTarget,
    ): void | Promise<void>;
}

export function seedRandom(seed: number): void;

// ---- Loaders ----

/** What GLTFLoader gives: three.js r165's \`GLTF\`. */
export interface GLTF {
    scene: Group;
    scenes: Group[];
    animations: AnimationClip[];
    cameras: (PerspectiveCamera | OrthographicCamera)[];
    asset: { version: string; generator?: string; copyright?: string; [key: string]: unknown };
    parser: {
        json: any;
        associations: Map<object, { nodes?: number; meshes?: number; primitives?: number; materials?: number; textures?: number } | undefined>;
        getDependency(type: string, index: number): Promise<any>;
        getDependencies(type: string): Promise<any[]>;
    };
    userData: Record<string, unknown>;
}

/**
 * three.js r165 \`GLTFLoader\`. The parser is Rust (\`src/loaders/gltf\`), which
 * also decodes Draco, meshopt, KTX2 and quantized data; the decoder setters
 * are accepted for compatibility.
 */
export class GLTFLoader {
    constructor(manager?: LoadingManager);
    path: string;
    resourcePath: string;
    crossOrigin: string;
    withCredentials: boolean;
    requestHeader: Record<string, string>;
    load(
        url: string,
        onLoad: (gltf: GLTF) => void,
        onProgress?: (event: ProgressEvent) => void,
        onError?: (err: unknown) => void,
    ): void;
    loadAsync(url: string, onProgress?: (event: ProgressEvent) => void): Promise<GLTF>;
    parse(
        data: ArrayBuffer | string | object,
        path: string,
        onLoad: (gltf: GLTF) => void,
        onError?: (err: unknown) => void,
    ): void;
    parseAsync(data: ArrayBuffer | string | object, path: string): Promise<GLTF>;
    setPath(path: string): this;
    setResourcePath(path: string): this;
    setCrossOrigin(crossOrigin: string): this;
    setWithCredentials(value: boolean): this;
    setRequestHeader(header: Record<string, string>): this;
    setDRACOLoader(loader: unknown): this;
    setKTX2Loader(loader: unknown): this;
    setMeshoptDecoder(decoder: unknown): this;
    register(callback: (parser: GLTF['parser']) => { name: string; [hook: string]: unknown }): this;
    unregister(callback: (parser: GLTF['parser']) => unknown): this;
}

export class LoadingManager {
    onStart?: (url: string, loaded: number, total: number) => void;
    onLoad?: () => void;
    onProgress?: (url: string, loaded: number, total: number) => void;
    onError?: (url: string) => void;
}

/**
 * three.js r165 \`Raycaster\`, run in JS over the shim's objects: meshes (material
 * side, geometry groups + material arrays, morph targets), skinned and instanced
 * meshes, lines and points (\`params.Line\` / \`params.Points\` thresholds) and
 * sprites (needs \`camera\`, which \`setFromCamera\` sets).
 */
export class Raycaster {
    ray: Ray;
    near: number;
    far: number;
    camera: PerspectiveCamera | OrthographicCamera | null;
    layers: Layers;
    params: {
        Mesh: Record<string, unknown>;
        Line: { threshold: number };
        LOD: Record<string, unknown>;
        Points: { threshold: number };
        Sprite: Record<string, unknown>;
    };
    /**
     * three-mesh-bvh: a mesh with a \`geometry.boundsTree\` reports only its nearest
     * hit. Takes effect once \`acceleratedRaycast\` is installed (\`installMeshBvh\`).
     */
    firstHitOnly: boolean;
    constructor(origin?: Vector3, direction?: Vector3, near?: number, far?: number);
    set(origin: Vector3, direction: Vector3): this;
    setFromCamera(coords: Vector2, camera: PerspectiveCamera | OrthographicCamera): this;
    setFromXRController(controller: unknown): this;
    /** Hits on \`object\` and, when \`recursive\` (default true), its descendants, nearest first. */
    intersectObject(object: unknown, recursive?: boolean, intersects?: Intersection[]): Intersection[];
    intersectObjects(objects: unknown[], recursive?: boolean, intersects?: Intersection[]): Intersection[];
}

/** three.js \`intersection.face\`: the triangle a mesh hit landed on. */
export interface Face {
    a: number;
    b: number;
    c: number;
    /** Geometric normal, in the object's local space. */
    normal: Vector3;
    materialIndex: number;
}

/**
 * A raycast hit, as three.js reports it. Which fields are present depends on what
 * was hit: meshes give \`face\`, \`faceIndex\` and (with those attributes) \`uv\`,
 * \`uv1\`, \`normal\`; instanced meshes add \`instanceId\`; lines give \`index\` with
 * \`face\` / \`faceIndex\` null; points give \`index\` and \`distanceToRay\`; sprites
 * give \`uv\`.
 */
export interface Intersection {
    distance: number;
    point: Vector3;
    object: unknown;
    face?: Face | null;
    faceIndex?: number | null;
    uv?: Vector2 | null;
    uv1?: Vector2 | null;
    /** Interpolated \`normal\` attribute, local space, facing the ray. */
    normal?: Vector3 | null;
    instanceId?: number;
    index?: number;
    distanceToRay?: number;
    /**
     * threers extension: the polygon (\`BufferGeometry.polygons\` entry) the hit
     * triangle belongs to — the quad, not half of it — or null without a grouping.
     */
    polygonIndex?: number | null;
    /** threers extension (three.js r166+): the hit's weights on \`face.a\`, \`.b\`, \`.c\`. */
    barycoord?: Vector3;
}

export class Clock {
    autoStart: boolean;
    startTime: number;
    oldTime: number;
    elapsedTime: number;
    running: boolean;
    constructor(autoStart?: boolean);
    start(): void;
    getElapsedTime(): number;
    getDelta(): number;
}

export class Fog {
    color: Color;
    near: number;
    far: number;
    constructor(color: ThreersColorInput, near: number, far: number);
}

export class FogExp2 {
    isFogExp2: true;
    color: Color;
    density: number;
    constructor(color: ThreersColorInput, density: number);
}

export interface Material extends ThreersHandle {
    transparent?: boolean;
    opacity?: number;
    side?: number;
    depthWrite?: boolean;
    depthTest?: boolean;
}

export interface BufferGeometry extends ThreersHandle, ThreersEventTarget {
    attributes: Record<string, BufferAttribute>;
    /** Free the GPU buffers now, on every renderer (into its buffer pool), and dispatch \`dispose\`. Drawn again, it is re-uploaded. */
    dispose(): this;
    /** threers: upload at 36 bytes a vertex instead of 64 (normals 16-bit, colours and tangents 8-bit). Default false. */
    compactVertices: boolean;
    index: BufferAttribute | null;
    morphAttributes: { position?: BufferAttribute[] };
    setAttribute(name: string, attr: BufferAttribute): this;
    setIndex(index: BufferAttribute | Uint32Array | null): this;
    /**
     * threers extension: triangles per source polygon, in index order (\`2\` for a
     * quad). Wireframes then outline polygons instead of fan diagonals. Call after
     * \`setIndex\` / the last \`position\` change, which drop it. Throws unless every
     * count is ≥ 1 and they sum to the triangle count.
     */
    setPolygons(counts: Uint32Array | ArrayLike<number> | null): this;
    /** The polygon grouping, or null. */
    readonly polygons: Uint32Array | null;
    /**
     * threers extension: pair adjacent triangles back into quads (Blender's "Tris to
     * Quads"). Reorders the index and sets \`polygons\`; vertices are untouched.
     * Angles in radians, 40° each by default. Returns how many quads were formed.
     */
    inferQuads(maxFaceAngle?: number, maxShapeAngle?: number): number;
    /**
     * threers extension: Catmull–Clark subdivision, \`levels\` rounds (default 1,
     * at most 6). Returns a new indexed geometry whose faces are all quads, carried
     * as \`polygons\`, with \`position\` and smooth \`normal\` only (UVs and other
     * attributes are dropped). The cage is this geometry's polygons (its triangles
     * where it has none), welded by position; \`sharpBoundary\` (default true)
     * holds open borders in place. This geometry is untouched.
     */
    subdivide(levels?: number, options?: { sharpBoundary?: boolean }): BufferGeometry;
}

/** threers extension: a quad from four corners in winding order, meshed as a bilinear patch. */
// Merged into the class below: it has every BufferGeometry member, at run
// time from the shim, so declare them rather than list them twice.
export interface QuadGeometry extends BufferGeometry {}
export class QuadGeometry implements BufferGeometry {
    _w?: unknown;
    attributes: Record<string, BufferAttribute>;
    index: BufferAttribute | null;
    morphAttributes: { position?: BufferAttribute[] };
    type: 'QuadGeometry';
    parameters: { corners: number[]; widthSegments: number; heightSegments: number };
    constructor(
        corners?: Array<Vector3 | [number, number, number]> | ArrayLike<number>,
        widthSegments?: number,
        heightSegments?: number,
    );
    setAttribute(name: string, attr: BufferAttribute): this;
    setIndex(index: BufferAttribute | Uint32Array | null): this;
    setPolygons(counts: Uint32Array | ArrayLike<number> | null): this;
    readonly polygons: Uint32Array | null;
    inferQuads(maxFaceAngle?: number, maxShapeAngle?: number): number;
    subdivide(levels?: number, options?: { sharpBoundary?: boolean }): BufferGeometry;
    [key: string]: any;
}

/**
 * threers extension to the exporters: \`polygons: true\` writes each geometry's
 * \`polygons\` (from \`inferQuads\`, \`subdivide\`, \`setPolygons\`) as n-gon faces.
 * Default output is triangles.
 */
export interface ThreersPolygonExportOptions {
    polygons?: boolean;
}

/** @see three.js \`OBJExporter\` — threers shim implementation */
export class OBJExporter implements ThreersHandle {
    _w?: unknown;
    constructor();
    parse(object: Object3D, options?: ThreersPolygonExportOptions): string;
    [key: string]: any;
}

/** @see three.js \`PLYExporter\` — threers shim implementation (ASCII) */
export class PLYExporter implements ThreersHandle {
    _w?: unknown;
    constructor();
    parse(object: Object3D, onDone?: unknown, options?: ThreersPolygonExportOptions): string;
    [key: string]: any;
}

export type QuadViewPane = 'top' | 'front' | 'side' | 'perspective';

/**
 * threers extension: CAD quad viewport — top/front/side orthographic panes
 * (Y-up, third-angle) plus a perspective camera on one canvas. Rectangles are
 * bottom-left origin, CSS pixels.
 */
export class QuadView implements ThreersHandle {
    _w?: unknown;
    constructor();
    /** Grid order: top-left, top-right, bottom-left, bottom-right. */
    layout: [QuadViewPane, QuadViewPane, QuadViewPane, QuadViewPane];
    gap: number;
    border: number;
    margin: number;
    /** Gap/border colour; null leaves them untouched. */
    set gapColor(color: ThreersColorInput | null);
    setPaneBackground(pane: QuadViewPane, color: ThreersColorInput | null): this;
    maximized: QuadViewPane | null;
    toggleMaximize(pane: QuadViewPane): this;
    frameBox(box: Box3 | { min: Vector3; max: Vector3 }): this;
    frameScene(scene: Scene): boolean;
    readonly target: Vector3;
    paneRect(pane: QuadViewPane, width: number, height: number): Vector4 | null;
    paneRect(pane: QuadViewPane, renderer: WebGLRenderer): Vector4 | null;
    paneAt(x: number, y: number, width: number, height: number): QuadViewPane | null;
    paneAt(x: number, y: number, renderer: WebGLRenderer): QuadViewPane | null;
    fit(width: number, height: number): this;
    getOrthoCamera(pane: Exclude<QuadViewPane, 'perspective'>): unknown;
    render(renderer: WebGLRenderer, scene: Scene, camera: PerspectiveCamera): void;
}

export class BufferAttribute {
    /** Kept as given (a typed array keeps its type); null once an \`onUpload\` callback let it go. */
    array: ArrayLike<number> | null;
    itemSize: number;
    count: number;
    normalized: boolean;
    version: number;
    needsUpdate: boolean;
    constructor(array: ArrayLike<number>, itemSize: number);
    /** Runs (with \`this\` the attribute) once the array has gone to wasm; \`function () { this.array = null; }\` drops the page's copy. */
    onUpload(callback: (this: BufferAttribute) => void): this;
    onUploadCallback(this: BufferAttribute): void;
}

export class AnimationClip {
    name: string;
    duration: number;
    tracks: KeyframeTrack[];
    blendMode: number;
    constructor(name: string, duration: number, tracks: KeyframeTrack[]);
    static parse(json: unknown): AnimationClip;
    clone(): AnimationClip;
}

export class AnimationMixer {
    root: unknown;
    time: number;
    timeScale: number;
    constructor(root: unknown);
    clipAction(clip: AnimationClip, root?: unknown): AnimationAction;
    existingAction(clip: AnimationClip, root?: unknown): AnimationAction | null;
    stopAllAction(): this;
    update(delta: number): this;
}

export interface AnimationAction {
    clip: AnimationClip;
    enabled: boolean;
    paused: boolean;
    weight: number;
    timeScale: number;
    time: number;
    loop: number;
    blendMode: number;
    isRunning: boolean;
    play(): this;
    stop(): this;
    reset(): this;
    setLoop(mode: number, repetitions?: number): this;
    setEffectiveTimeScale(value: number): this;
    setEffectiveWeight(value: number): this;
    getEffectiveWeight(): number;
    getEffectiveTimeScale(): number;
    fadeIn(duration?: number): this;
    fadeOut(duration?: number): this;
    crossFadeFrom(fadeOutAction: AnimationAction, duration?: number, warp?: boolean): this;
    crossFadeTo(fadeInAction: AnimationAction, duration?: number, warp?: boolean): this;
}

export interface KeyframeTrack {
    name: string;
    times: Float32Array | number[];
    values: Float32Array | number[];
    modifiers?: object[];
    getValueSize?(): number;
}

export class Texture implements ThreersHandle, ThreersEventTarget {
    _w?: unknown;
    addEventListener(type: string, listener: (event: { type: string; target: unknown }) => void): void;
    removeEventListener(type: string, listener: (event: { type: string; target: unknown }) => void): void;
    hasEventListener(type: string, listener: (event: { type: string; target: unknown }) => void): boolean;
    dispatchEvent(event: { type: string; [key: string]: unknown }): void;
    /** Free the GPU copy now, on every renderer, and dispatch \`dispose\`. Drawn again, it is re-uploaded. */
    dispose(): void;
    image?: unknown;
    wrapS: number;
    wrapT: number;
    magFilter: number;
    minFilter: number;
    flipY: boolean;
    /** Build mipmaps on upload (with a mipmapped \`minFilter\`). */
    generateMipmaps: boolean;
    colorSpace: string;
    version: number;
    needsUpdate: boolean;
}

export class CubeTexture extends Texture {}

/** three.js \`DataTexture\`: raw pixels, RGBA8 unless \`format\` / \`type\` say otherwise. */
export class DataTexture extends Texture {
    /** \`type\` HalfFloatType with a Uint16Array, or FloatType with a Float32Array: linear HDR (kept as half floats). */
    constructor(data?: ArrayBufferView | null, width?: number, height?: number, format?: number, type?: number);
    format: number;
    type: number;
    image: { data: ArrayBufferView; width: number; height: number };
}

/** threers: the aperture's diffraction over the whole frame, convolved through an FFT. */
export interface GlarePassParameters {
    intensity?: number;
    /** The first dark ring's radius at 550 nm, in frame pixels. */
    size?: number;
    /** Straight blades; below 3, round. */
    blades?: number;
    rotation?: number;
    obstruction?: number;
    vanes?: number;
    vaneWidth?: number;
    spectral?: boolean;
    scatter?: number;
    /** FFT grid size, a power of two (64–2048). */
    resolution?: number;
}
export class GlarePass implements ThreersHandle, Pass {
    _w?: unknown;
    constructor(options?: GlarePassParameters);
    enabled: boolean;
    needsSwap: boolean;
    renderToScreen: boolean;
    intensity: number;
    size: number;
    blades: number;
    rotation: number;
    obstruction: number;
    vanes: number;
    vaneWidth: number;
    spectral: boolean;
    scatter: number;
    resolution: number;
    setSize(width: number, height: number): void;
    dispose(): void;
}

/** threers: progressive rendering in place of a RenderPass, into a 32-bit mean. */
export interface AccumulatePassParameters {
    jitter?: boolean;
    /** 0: no limit. */
    maxSamples?: number;
    autoReset?: boolean;
}
export class AccumulatePass implements ThreersHandle, Pass {
    _w?: unknown;
    constructor(scene: Scene, camera: PerspectiveCamera | OrthographicCamera, options?: AccumulatePassParameters);
    enabled: boolean;
    needsSwap: boolean;
    renderToScreen: boolean;
    scene: Scene;
    camera: PerspectiveCamera | OrthographicCamera;
    jitter: boolean;
    maxSamples: number;
    autoReset: boolean;
    /** Samples in the mean (read-only). */
    readonly samples: number;
    /** The mean (linear, half-float); null before the first frame. */
    readonly renderTarget: WebGLRenderTarget | null;
    reset(): void;
    setSize(width: number, height: number): void;
    dispose(): void;
}

export interface EXRExporterOptions {
    /** HalfFloatType (default) or FloatType. */
    type?: number;
    /** NO_COMPRESSION, ZIPS_COMPRESSION or ZIP_COMPRESSION (default). */
    compression?: number;
    /** threers: convert linear sRGB to ACEScg and record its primaries. */
    colorSpace?: 'acescg';
    /** threers: render passes as \`name.R\` … channels: targets, or RGBA pixels already read (top row first). */
    layers?: Record<string, WebGLRenderTarget | Uint16Array | Float32Array>;
    /** threers: layers written as they are under \`colorSpace\` (depths, redshifts, IDs). */
    dataLayers?: string[];
}
/** three.js \`EXRExporter\`. */
export class EXRExporter {
    parse(texture: DataTexture, options?: EXRExporterOptions): Uint8Array;
    parse(renderer: WebGLRenderer, renderTarget: WebGLRenderTarget, options?: EXRExporterOptions): Promise<Uint8Array>;
}
export const NO_COMPRESSION: 0;
export const ZIPS_COMPRESSION: 2;
export const ZIP_COMPRESSION: 3;

export class CanvasTexture extends Texture {}

export interface MeshStandardMaterialParameters {
    color?: ThreersColorInput;
    roughness?: number;
    metalness?: number;
    map?: Texture | null;
    normalMap?: Texture | null;
    emissive?: ThreersColorInput;
    emissiveIntensity?: number;
    transparent?: boolean;
    opacity?: number;
    side?: number;
}

export class MeshStandardMaterial implements Material {
    _w?: unknown;
    constructor(parameters?: MeshStandardMaterialParameters);
}

export class MeshBasicMaterial implements Material {
    _w?: unknown;
    constructor(parameters?: { color?: ThreersColorInput; map?: Texture | null; transparent?: boolean; opacity?: number; side?: number });
}

export class BoxGeometry {
    _w?: unknown;
    parameters: { width: number; height: number; depth: number };
    constructor(width?: number, height?: number, depth?: number);
}

export class SphereGeometry {
    _w?: unknown;
    constructor(radius?: number, widthSegments?: number, heightSegments?: number);
}

export class PlaneGeometry {
    _w?: unknown;
    constructor(width?: number, height?: number);
}

export class AmbientLight {
    _w?: unknown;
    constructor(color?: ThreersColorInput, intensity?: number);
}

export class DirectionalLight {
    _w?: unknown;
    position: Vector3;
    castShadow: boolean;
    shadow: unknown;
    constructor(color?: ThreersColorInput, intensity?: number);
}

export class PointLight {
    _w?: unknown;
    position: Vector3;
    constructor(color?: ThreersColorInput, intensity?: number, distance?: number, decay?: number);
}

export class SpotLight {
    _w?: unknown;
    position: Vector3;
    constructor(color?: ThreersColorInput, intensity?: number, distance?: number, angle?: number, penumbra?: number, decay?: number);
}

export class HemisphereLight {
    _w?: unknown;
    constructor(skyColor?: ThreersColorInput, groundColor?: ThreersColorInput, intensity?: number);
}

// ---- Video export (native-codec) ----
// Re-exporting does not bring a name into scope; these do, for the
// signatures below that use them.
import {
    VideoFormat,
    BrowserVideoFormat,
    VideoExporter,
    VideoExportResult,
    VideoExportError,
    VideoExportErrorCode,
    VideoExportEvent,
    VideoExportProgressEvent,
    VideoEncodeWorker,
    isVideoExportAvailable,
    assertVideoExportAvailable,
    parseVideoFormat,
    formatVideoProgress,
    emitProgress,
    formatBytes,
    alignVideoSize,
    alignVideoSizeForMp4,
    videoMimeType,
    videoFilename,
    encodeVideoFrames,
    encodeVideoFramesInWorker,
    downloadVideoBytes,
    encodeAndDownloadVideoFrames,
    encodeGifRgba,
    encodeApngRgba,
    encodeWebmRgba,
    encodeMp4Rgba,
    getSharedEncodeWorker,
    transferFrameBuffer,
} from './video-export.js';
import type {
    VideoFormatName,
    BrowserVideoFormatName,
    VideoEncodeOptions,
    VideoExportOptions,
    VideoDownloadOptions,
    VideoExportProgress,
    VideoExportPhase,
    VideoFormatPresetOptions,
    VideoEncodeWorkerOptions,
    VideoEncodeStreamOptions,
    VideoExportStartDetail,
    VideoExportCompleteDetail,
    VideoExportErrorDetail,
} from './video-export.js';

export {
    VideoFormat,
    BrowserVideoFormat,
    VideoExporter,
    VideoExportResult,
    VideoExportError,
    VideoExportErrorCode,
    VideoExportEvent,
    VideoExportProgressEvent,
    VideoEncodeWorker,
    isVideoExportAvailable,
    assertVideoExportAvailable,
    parseVideoFormat,
    formatVideoProgress,
    emitProgress,
    formatBytes,
    alignVideoSize,
    alignVideoSizeForMp4,
    videoMimeType,
    videoFilename,
    encodeVideoFrames,
    encodeVideoFramesInWorker,
    downloadVideoBytes,
    encodeAndDownloadVideoFrames,
    encodeGifRgba,
    encodeApngRgba,
    encodeWebmRgba,
    encodeMp4Rgba,
    getSharedEncodeWorker,
    transferFrameBuffer,
} from './video-export.js';

export type {
    VideoFormatName,
    BrowserVideoFormatName,
    VideoEncodeOptions,
    VideoExportOptions,
    VideoDownloadOptions,
    VideoExportProgress,
    VideoExportPhase,
    VideoFormatPresetOptions,
    VideoEncodeWorkerOptions,
    VideoEncodeStreamOptions,
    VideoExportStartDetail,
    VideoExportCompleteDetail,
    VideoExportErrorDetail,
} from './video-export.js';

export type SceneVideoExportOptions = Omit<VideoEncodeOptions, 'width' | 'height'> & {
    /** Defaults to canvas drawing-buffer width when omitted. */
    width?: number;
    /** Defaults to canvas drawing-buffer height when omitted. */
    height?: number;
    /** Frame count (alias: \`frames\`). Defaults to 30 for \`VideoExporter.from()\`. */
    frameCount?: number;
    frames?: number;
    /** Alternative to frameCount: \`round(duration * fps)\` seconds. */
    duration?: number;
    update?: (frameIndex: number, frameCount: number) => void;
    onFrame?: (frameIndex: number, frameCount: number) => void;
    renderTarget?: WebGLRenderTarget;
    /** Ring of targets for pipelined capture (length ≥ concurrency). */
    renderTargets?: WebGLRenderTarget[];
    /** Yield to the event loop between frames (default: true when sequential, false when pipelined). */
    yield?: boolean;
    /**
     * Pipeline GPU readbacks across multiple render targets.
     * \`true\` → 2 in flight; a number sets concurrency (1–8).
     * Worker encode defaults to 3 when neither \`parallel\` nor \`concurrency\` is set.
     */
    parallel?: boolean | number;
    /** Explicit in-flight readback count (1–8). Overrides \`parallel\`. */
    concurrency?: number;
    /** Encode captured frames in a Web Worker (wasm off main thread; streams frames as they land). */
    encodeInWorker?: boolean;
    worker?: boolean | VideoEncodeWorker;
    wasmUrl?: string;
    workerUrl?: string;
    /** Frames per worker postMessage while streaming (default 4). */
    streamBatchSize?: number;
    /**
     * Clear a top-left corner to alpha=0 each frame (boolean or pixel size).
     * Prefer \`mapFrame\` for custom transforms.
     */
    transparentCornerPunch?: boolean | number;
};

export type SceneVideoExporter = VideoExporter & {
    frames(n: number): SceneVideoExporter;
    duration(seconds: number): SceneVideoExporter;
    update(fn: (frameIndex: number, frameCount: number) => void): SceneVideoExporter;
    yieldBetweenFrames(on?: boolean): SceneVideoExporter;
    transparentCornerPunch(on?: boolean | number): SceneVideoExporter;
    /** Pipeline readbacks: \`true\` → 2, or pass 1–8. */
    parallel(n?: boolean | number): SceneVideoExporter;
    concurrency(n: number): SceneVideoExporter;
    /** Encode on a Web Worker; frames stream during capture. */
    worker(on?: boolean): SceneVideoExporter;
    on(type: string, listener: EventListenerOrEventListenerObject, options?: boolean | AddEventListenerOptions): SceneVideoExporter;
    off(type: string, listener: EventListenerOrEventListenerObject, options?: boolean | EventListenerOptions): SceneVideoExporter;
    once(type: string, listener: EventListenerOrEventListenerObject): SceneVideoExporter;
    export(overrides?: Partial<SceneVideoExportOptions>): Promise<VideoExportResult>;
    download(
        filenameOrOverrides?: string | Partial<SceneVideoExportOptions>,
    ): Promise<VideoExportResult>;
};

declare module './video-export.js' {
    namespace VideoExporter {
        function from(
            renderer: WebGLRenderer,
            scene: Scene,
            camera: PerspectiveCamera | OrthographicCamera | Camera,
            options?: Partial<SceneVideoExportOptions>,
        ): SceneVideoExporter;
    }
}

export function captureSceneFrames(
    renderer: WebGLRenderer,
    scene: Scene,
    camera: PerspectiveCamera | OrthographicCamera | Camera,
    options?: Partial<SceneVideoExportOptions>,
): Promise<Uint8Array[]>;
export function exportSceneVideo(
    renderer: WebGLRenderer,
    scene: Scene,
    camera: PerspectiveCamera | OrthographicCamera | Camera,
    options?: Partial<SceneVideoExportOptions>,
): Promise<VideoExportResult>;
export function exportAndDownloadSceneVideo(
    renderer: WebGLRenderer,
    scene: Scene,
    camera: PerspectiveCamera | OrthographicCamera | Camera,
    options?: Partial<SceneVideoExportOptions>,
): Promise<VideoExportResult>;
`;

const manualNames = new Set(
    MANUAL.split('\n')
        .map((line) => line.match(/^export (?:class|interface|type|function|const) (\w+)/))
        .filter(Boolean)
        .map((m) => m[1]),
);
manualNames.add('ThreersInitOptions');
manualNames.add('ThreersEventTarget');
manualNames.add('ThreersRendererParameters');
manualNames.add('ThreersHandle');
manualNames.add('ThreersColorInput');
manualNames.add('WebGLRenderTargetOptions');
manualNames.add('MeshStandardMaterialParameters');
manualNames.add('Intersection');
manualNames.add('Face');
manualNames.add('AnimationAction');
manualNames.add('Pass');
manualNames.add('VideoFormat');
manualNames.add('BrowserVideoFormat');
manualNames.add('VideoFormatName');
manualNames.add('BrowserVideoFormatName');
manualNames.add('VideoEncodeWorker');
manualNames.add('VideoEncodeWorkerOptions');
manualNames.add('encodeVideoFramesInWorker');
manualNames.add('VideoExportEvent');
manualNames.add('VideoExportProgressEvent');
manualNames.add('emitProgress');
manualNames.add('VideoExportStartDetail');
manualNames.add('VideoExportCompleteDetail');
manualNames.add('VideoExportErrorDetail');
manualNames.add('VideoFormatPresetOptions');
manualNames.add('VideoExporter');
manualNames.add('VideoExportResult');
manualNames.add('VideoExportError');
manualNames.add('VideoExportErrorCode');
manualNames.add('VideoEncodeOptions');
manualNames.add('VideoExportOptions');
manualNames.add('VideoDownloadOptions');
manualNames.add('VideoExportProgress');
manualNames.add('VideoExportPhase');
manualNames.add('SceneVideoExportOptions');
manualNames.add('SceneVideoExporter');
manualNames.add('isVideoExportAvailable');
manualNames.add('assertVideoExportAvailable');
manualNames.add('parseVideoFormat');
manualNames.add('formatVideoProgress');
manualNames.add('formatBytes');
manualNames.add('alignVideoSize');
manualNames.add('alignVideoSizeForMp4');
manualNames.add('videoMimeType');
manualNames.add('videoFilename');
manualNames.add('encodeVideoFrames');
manualNames.add('downloadVideoBytes');
manualNames.add('encodeAndDownloadVideoFrames');
manualNames.add('encodeGifRgba');
manualNames.add('encodeApngRgba');
manualNames.add('encodeWebmRgba');
manualNames.add('encodeMp4Rgba');
manualNames.add('getSharedEncodeWorker');
manualNames.add('transferFrameBuffer');
manualNames.add('VideoEncodeStreamOptions');
manualNames.add('CaptionTrack');
manualNames.add('CaptionOverlay');
manualNames.add('captureSceneFrames');
manualNames.add('exportSceneVideo');
manualNames.add('exportAndDownloadSceneVideo');

// The shim's post-processing passes (\`extends _Pass\`): typed as \`Pass\`, or
// \`composer.addPass(new UnrealBloomPass(...))\` does not type-check, since an
// index signature does not stand in for \`Pass\`'s named fields.
const passClasses = new Set([...src.matchAll(/^export class (\w+) extends _Pass\b/gm)].map((m) => m[1]));
const stubs = exports
    .filter((e) => e.kind === 'class' && !manualNames.has(e.name))
    .map((e) => {
        if (passClasses.has(e.name)) {
            return `/** @see three.js \`${e.name}\` — threers shim implementation */\nexport class ${e.name} implements ThreersHandle, Pass {\n    _w?: unknown;\n    constructor(...args: any[]);\n    enabled: boolean;\n    needsSwap: boolean;\n    renderToScreen: boolean;\n    [key: string]: any;\n}\n`;
        }
        return `/** @see three.js \`${e.name}\` — threers shim implementation */\nexport class ${e.name} implements ThreersHandle {\n    _w?: unknown;\n    constructor(...args: any[]);\n    [key: string]: any;\n}\n`;
    })
    .join('\n');

const funcStubs = exports
    .filter((e) => e.kind === 'function' && !manualNames.has(e.name))
    .map((e) => `export function ${e.name}(...args: any[]): any;\n`)
    .join('\n');

const constStubs = exports
    .filter((e) => e.kind === 'const' && !manualNames.has(e.name))
    .map((e) => `export const ${e.name}: any;\n`)
    .join('\n');

// Names the hand-written block declares only as types (an interface, a type
// alias) that the shim exports as values — a class or a const. \`THREE.X\`
// and \`new X()\` need the value side too: an interface merges with a const of
// the same name, and an alias of a class takes that class's constructor.
const typeOnly = new Map();
for (const m of MANUAL.matchAll(/^export interface (\w+)/gm)) typeOnly.set(m[1], null);
for (const m of MANUAL.matchAll(/^export type (\w+)\s*=\s*(\w+);/gm)) typeOnly.set(m[1], m[2]);
for (const m of MANUAL.matchAll(/^export (?:declare )?(?:class|const|function) (\w+)/gm)) typeOnly.delete(m[1]);
const valueTwins = [...typeOnly]
    .filter(([name]) => exportNames.has(name))
    .map(([name, alias]) => alias
        ? `export declare const ${name}: typeof ${alias};`
        : `export declare const ${name}: { new (...args: any[]): ${name}; prototype: ${name}; [key: string]: any };`)
    .join('\n');

// The constants' literal values (`ACESFilmicToneMapping: 4`), so their type
// comes from what they hold rather than from what they are called.
const literalTypes = new Map();
for (const m of threeBlock.matchAll(/\b([A-Za-z_]\w*)\s*:\s*(-?\d|'|")/g)) {
    literalTypes.set(m[1], /^-?\d/.test(m[2]) ? 'number' : 'string');
}

const namespaceEntries = [...new Set([...threeKeys, ...exportNames])].sort().map((key) => {
    if (exportNames.has(key) || manualNames.has(key)) {
        return `    ${key}: typeof ${key};`;
    }
    if (literalTypes.has(key)) {
        return `    readonly ${key}: ${literalTypes.get(key)};`;
    }
    if (/^[A-Z][A-Z0-9_]+$/.test(key) || /Format$|Type$|Filter$|Mapping$|Side$|Blending$|Depth$|Stencil|Factor$|Equation$|Compare$|Usage$|Ending$|Mode$|Operation$/.test(key)) {
        return `    readonly ${key}: number;`;
    }
    if (key.endsWith('ColorSpace') || key.endsWith('Transfer') || key.endsWith('Encoding') || key === 'GLSL1' || key === 'GLSL3' || key.endsWith('BindMode')) {
        return `    readonly ${key}: string;`;
    }
    if (key === 'DefaultUp' || key === 'TOUCH' || key === 'REVISION') {
        return `    readonly ${key}: any;`;
    }
    return `    readonly ${key}: any;`;
});

const namespaceType = `export interface ThreersNamespace {\n${namespaceEntries.join('\n')}\n}\n\ndeclare const THREE: ThreersNamespace;\nexport default THREE;\n`;

const header = `/**
 * TypeScript definitions for threers \`threejs-shim.js\` (three.js-compatible browser API).
 *
 * AUTO-GENERATED — do not edit by hand. Run: \`node web/scripts/generate-shim-types.mjs\`
 *
 * For overlapping APIs, shapes follow three.js r165. Install \`three\` for richer
 * types when porting existing three.js code:
 *   npm install three @types/three
 */

export * from './pkg/threers.js';

`;

const out = [header, MANUAL.trim(), valueTwins, stubs, funcStubs, constStubs, namespaceType].filter(Boolean).join('\n\n');
// `--check`: fail if the file on disk is not what this would write — it
// is generated and gitignored, so a hand edit or a stale copy is otherwise
// invisible until a consumer's type-check breaks.
if (process.argv.includes('--check')) {
    const onDisk = fs.existsSync(outPath) ? fs.readFileSync(outPath, 'utf8') : null;
    if (onDisk !== out) {
        console.error(`${outPath} is not what the generator writes; run node web/scripts/generate-shim-types.mjs`);
        process.exit(1);
    }
    console.log(`==> ${outPath} is current`);
} else {
    fs.writeFileSync(outPath, out);
    console.log(`==> wrote ${outPath} (${exports.length} exports, ${threeKeys.length} THREE keys)`);
}
