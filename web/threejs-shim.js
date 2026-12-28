import init, {
    // renderer + scene + camera
    WebRenderer, WebRenderTarget, WebCubeRenderTarget, WebScene, WebCamera, WebObjectHandle,
    WebSceneMirror, shimSameNumbers, shimChangedSlots, shimFlagged,
    // geometries
    WebGeometry, WebBufferGeometry, WebBufferAttribute, WebGeometryNodesSimulator,
    MeshBuilder as WebMeshBuilder, meshReport as _wasmMeshReport,
    // materials
    WebMaterial,
    WebShaderMaterial,
    // lights
    WebLight,
    // math
    WebColor, WebVector2, WebVector3, WebVector4, WebBox3,
    materialPreset as _wasmMaterialPreset,
    // material options (src/wasm/shim_materials.rs)
    shimMaterialBaseOptions, shimMaterialNextVersion, shimMaterialCopyKeys, shimPhysicalOptions,
    shimPhysicalKeys, shimPhysicalMapKeys, shimPresetColorKeys, shimIorToReflectivity,
    shimReflectivityToIor, shimTransparencyMode, shimAtmosphereOptions, shimShaderMaterialApply,
    shimBackgroundScaled, shimBackgroundTargetSize,
    shimIsNoRendererError, shimTextureUvRows, shimTextureUvSyncSlots, shimTextureFilterSyncSlots,
    shimTextureRebindSlots, shimTextureLiveSlots, shimTextureStaleSlots,
    shimColorSlotKeys, shimColorSlotSetters, shimShaderVolumeSlots, shimVolumeClearSlots,
    shimVolumeUploadSlots, shimVolumeIsF32, shimVolumeChannels, shimCubeFacesReady, shimCubeFaceSize,
    shimCubeFaceRawSlots, shimCubeFaceDrawnSlots,
    // textures
    WebTexture, WebCubeTexture, WebDataTexture,
    // lights, SphericalHarmonics3 and texture bookkeeping (src/wasm/shim_textures.rs)
    shimLightDirection, shimPointLightPower, shimPointLightIntensity, shimSpotLightPower,
    shimSpotLightIntensity, shimSpotLightDefaultAngle, shimRectAreaLightPower,
    shimRectAreaLightIntensity, shimShadowCameraDefaults, shimShadowDefaults, shimLightMapNextId,
    shimLightMapKey, shimSh3GetAt, shimSh3GetIrradianceAt, shimSh3BasisAt, shimSh3Add,
    shimSh3AddScaled, shimSh3Scale, shimSh3Lerp, shimSh3Equals, shimTextureDefaults,
    shimData3DTextureDefaults, shimTextureNextVersion, shimTextureWhitePixel,
    shimCubeTextureIsRefraction, shimCubeTextureDefaultMapping, shimRgba8Css, shimRgba8Hex,
    shimVideoGpuPlan, shimVideoShouldCopy, shimVideoHasFrame, shimVideoCanvasSize,
    // curves
    WebCurve,
    WebShapeCurvePath, WebShapeList, WebFont, shapeUtilsArea, shapeUtilsTriangulate, shapeUtilsTrimmed,
    // animation
    WebAnimClip, WebAnimTrack, WebInterpolant, WebAnimationMixer, WebAnimationObjectGroup, WebPropertyMixer,
    setAnimationCallbacks, setAnimationNodeUuid, dropAnimationNode, takeAnimationWrites, takeAnimationStringWrites,
    takeAnimationReleased, animationWritesPending, trackModifierRemapTime, trackModifierApplyValue,
    parseTrackName, sanitizeNodeName, getKeyframeOrder,
    animInterpolantFactoryName, animInterpolationOf, animValueSize, animEncodeTrackModifiers, animFindIndexBy,
    animSortedSourceIndices, animFlattenJSON, animUncachedIds, animAnyUnlike,
    animNewNodeKey, animObjectPath, animObjectError, animVersionKey, animCopyCount, animArrayWidth,
    animWriteRecords, animSplitPairs, animSameItems,
    // controls
    WebOrbitControls, WebTrackballControls, WebFirstPersonControls,
    WebPointerLockControls, WebArcballControls,
    // helpers
    WebAxesHelper, WebGridHelper, WebPolarGridHelper,
    // debug helpers, three.js r165 geometry (src/wasm/extras.rs)
    helperDirectionalLight, helperHemisphereLight, helperPointLight, helperSpotLight,
    helperPerspectiveProjection, helperOrthographicProjection, helperCamera,
    helperArrowQuaternion, helperArrow, helperPlane, helperSkeleton, helperBoxOfObjects,
    helperBox3, helperVertexNormals, helperRectAreaLight, helperRectAreaLightColor,
    // loaders
    WebObjLoader, WebStlLoader, WebPlyLoader, WebHdrLoader,
    WebFbxLoader, WebColladaLoader, WebExrLoader,
    WebAlembicLoader, WebKtx2Loader, WebDracoLoader,
    // exporters (src/wasm/exporters.rs)
    WebSceneExporter,
    // audio
    WebAudio, WebAudioListener,
    // post-fx
    WebEffectComposer, WebPass, WebPmremGenerator,
    // extras
    WebOctree, WebThreeSimplexNoise, WebMarchingCubes,
    // alt renderers
    WebCss2dRenderer, WebSvgRenderer,
    // stats
    WebStats,
    // raycaster + clock
    WebRaycaster, WebTreeWalk, shimDistanceOrder, WebClock,
    // geometry generators (src/wasm/generators.rs)
    WebConvexHull,
    // the scratch buffer the src/wasm/shim_*.rs kernels pass numbers through
    shimScratchPtr, shimScratchLen, shimMemory,
    // renderer, cameras and render targets (src/wasm/shim_renderer.rs)
    shimPerspectiveProjection, shimOrthographicProjection, shimViewAspect, shimFilmWidth,
    shimFilmHeight, shimFovFromFocalLength, shimFocalLength, shimEffectiveFov, shimStereoEyes,
    shimCubeCameraFaces, shimCubeFaceTarget,shimRenderTargetSize, shimDrawingBufferSize,
    shimUploadBudget, shimBufferPoolBytes, shimNextFrame, shimSkipFrame, shimFurStep,
    shimClearBackground, shimClearColorHex, shimClearColorRgbHex, shimClearAlpha,
    shimEnvironmentMethod, shimPmremEquirectPlan, shimPmremSceneSize,
    // Post-processing passes and the composer (src/wasm/shim_postfx.rs)
    encodeExr, shimEv100, shimExposure, shimApertureRadius,
    shimPassNew, shimPassSet, shimPassApply, shimPassAssign, shimPassGroupNames, shimPassSetSize,
    shimPassSetLut, shimPassSchema, shimComposerSetSize, shimComposerIsLastEnabled, shimComposerSlots,
    // Color + ColorManagement (src/wasm/shim_color.rs)
    shimColorManagementSetEnabled, shimColorManagementSetWorking, shimColorSpaceInfo,
    shimColorConvert, shimColorWorking, shimColorTransfer, shimColorSetHex, shimColorSetHSL,
    shimColorSetStyle, shimColorSetColorName, shimColorGetHex, shimColorGetHexString,
    shimColorGetStyle, shimColorGetHSL, shimColorOffsetHSL, shimColorLerpHSL, shimColorLerp,
    shimColorCombine, shimColorScalar, shimColorApplyMatrix3, shimColorNames,
    // Box2, Box3, Sphere, Ray, Plane, Triangle, Frustum, Spherical, Cylindrical,
    // Line3 and OBB (src/wasm/shim_bounds.rs)
    shimBox2ClampPoint, shimBox2ContainsBox, shimBox2ContainsPoint, shimBox2DistanceToPoint,
    shimBox2ExpandByPoint, shimBox2ExpandByScalar, shimBox2ExpandByVector, shimBox2GetCenter,
    shimBox2GetParameter, shimBox2GetSize, shimBox2Intersect, shimBox2IntersectsBox,
    shimBox2IsEmpty, shimBox2SetFromCenterAndSize, shimBox2SetFromPoints, shimBox2Translate,
    shimBox2Union, shimBox3ApplyMatrix4, shimBox3ClampPoint, shimBox3ContainsBox,
    shimBox3ContainsPoint, shimBox3DistanceToPoint, shimBox3ExpandByPoint, shimBox3ExpandByScalar,
    shimBox3ExpandByVector, shimBox3GetBoundingSphere, shimBox3GetCenter, shimBox3GetParameter,
    shimBox3GetSize, shimBox3Intersect, shimBox3IntersectsBox, shimBox3IntersectsPlane,
    shimBox3IntersectsSphere, shimBox3IntersectsTriangle, shimBox3IsEmpty, shimBox3SetFromArray,
    shimBox3SetFromCenterAndSize, shimBox3Translate, shimBox3Union, shimBox3UnionTransformed,
    shimCylindricalSetFromCartesianCoords, shimFrustumContainsPoint, shimFrustumIntersectsBox,
    shimFrustumIntersectsSphere, shimFrustumIntersectsSphereTransformed,
    shimFrustumIntersectsSprite, shimFrustumSetFromProjectionMatrix, shimLine3ApplyMatrix4,
    shimLine3At, shimLine3ClosestPointToPoint, shimLine3ClosestPointToPointParameter,
    shimLine3Delta, shimLine3Distance, shimLine3DistanceSq, shimLine3GetCenter, shimObbApplyMatrix4,
    shimObbClampPoint, shimObbContainsPoint, shimObbFromBox3, shimObbGetSize, shimObbIntersectRay,
    shimObbIntersectsBox3, shimObbIntersectsObb, shimObbIntersectsPlane, shimObbIntersectsRay,
    shimObbIntersectsSphere, shimPlaneApplyMatrix4, shimPlaneCoplanarPoint,
    shimPlaneDistanceToPoint, shimPlaneDistanceToSphere, shimPlaneIntersectLine,
    shimPlaneIntersectsLine, shimPlaneNegate, shimPlaneNormalize, shimPlaneProjectPoint,
    shimPlaneSetFromCoplanarPoints, shimPlaneSetFromNormalAndCoplanarPoint, shimPlaneTranslate,
    shimRayApplyMatrix4, shimRayAt, shimRayClosestPointToPoint, shimRayDistanceSqToPoint,
    shimRayDistanceSqToSegment, shimRayDistanceToPlane, shimRayDistanceToPoint, shimRayIntersectBox,
    shimRayIntersectPlane, shimRayIntersectSphere, shimRayIntersectTriangle, shimRayIntersectsBox,
    shimRayIntersectsPlane, shimRayIntersectsSphere, shimRayLookAt, shimRayRecast,
    shimSphereApplyMatrix4, shimSphereClampPoint, shimSphereContainsPoint,
    shimSphereDistanceToPoint, shimSphereExpandByPoint, shimSphereGetBoundingBox,
    shimSphereIntersectsPlane, shimSphereIntersectsSphere, shimSphereIsEmpty,
    shimSphereSetFromPoints, shimSphereTranslate, shimSphereUnion, shimSphericalMakeSafe,
    shimSphericalSetFromCartesianCoords, shimTriangleClosestPointToPoint, shimTriangleContainsPoint,
    shimTriangleGetArea, shimTriangleGetBarycoord, shimTriangleGetInterpolation,
    shimTriangleGetMidpoint, shimTriangleGetNormal, shimTriangleIsFrontFacing,
} from './pkg/threers.js';
// BufferAttribute, InterleavedBuffer(Attribute), BufferGeometry kernels
// (src/wasm/shim_geometry.rs): typed arrays in as slices, one set a type.
import {
    shimAttrTransformF32, shimAttrNormalizeF32, shimAttrGatherF32, shimAttrPackedF32, shimAttrValuesF32, shimAttrScatterF32, shimAttrExpandF32,
    shimAttrTransformF64, shimAttrNormalizeF64, shimAttrGatherF64, shimAttrPackedF64, shimAttrValuesF64, shimAttrScatterF64, shimAttrExpandF64,
    shimAttrTransformI8, shimAttrNormalizeI8, shimAttrGatherI8, shimAttrPackedI8, shimAttrValuesI8, shimAttrScatterI8, shimAttrExpandI8,
    shimAttrTransformU8, shimAttrNormalizeU8, shimAttrGatherU8, shimAttrPackedU8, shimAttrValuesU8, shimAttrScatterU8, shimAttrExpandU8,
    shimAttrTransformI16, shimAttrNormalizeI16, shimAttrGatherI16, shimAttrPackedI16, shimAttrValuesI16, shimAttrScatterI16, shimAttrExpandI16,
    shimAttrTransformU16, shimAttrNormalizeU16, shimAttrGatherU16, shimAttrPackedU16, shimAttrValuesU16, shimAttrScatterU16, shimAttrExpandU16,
    shimAttrTransformI32, shimAttrNormalizeI32, shimAttrGatherI32, shimAttrPackedI32, shimAttrValuesI32, shimAttrScatterI32, shimAttrExpandI32,
    shimAttrTransformU32, shimAttrNormalizeU32, shimAttrGatherU32, shimAttrPackedU32, shimAttrValuesU32, shimAttrScatterU32, shimAttrExpandU32,
    shimAttrDecode, shimAttrEncode, shimAttrItemCount, shimNextVersion,
    shimGeomComputeVertexNormals, shimGeomComputeVertexNormalsF64, shimGeomComputeTangents, shimGeomTriangleCount,
    shimGeomCheckPolygons, shimGeomMergeLength, shimGeomInferQuadsAngle, shimGeomSegments, shimGeomQuadCorners,
    shimGeomExtrudeUvPlan, shimGeomParametricSamples, shimGeomParametric, shimGeomParametricDefault,
    shimGeomRoundedBoxDivisions, shimGeomRoundedBoxSegments,
    shimGeomKlein, shimGeomMobius, shimGeomPlane, shimGeomMerge, shimGeomConcat, shimGeomInterleave,
    shimGeomEstimateBytes, shimGeomStripToSegments, shimGeomHalfEdges,
} from './pkg/threers.js';
// The add-ons, loaders, helpers and video capture options (src/wasm/shim_misc.rs,
// shim_loaders.rs, shim_helpers.rs, shim_renderer.rs).
import {
    shimImprovedNoise, shimImageVisibility, shimImageVisibilityGrid, shimSimplexPermutation, shimCaptureFrames, shimCaptureConcurrency,
    shimCornerPunchSize, shimPunchCorner, shimAverage, shimCandleSeed, shimSvgRenderInfo,
    shimResolveUrl, shimGltfResourcePath, shimParseMtl, shimArrowHead, shimObliqueNearPlane,
} from './pkg/threers.js';
// Camera paths, animators, shot timelines, Tween / Spring / Timeline / PoseBlend
// and QuadView's layout size (src/wasm/shim_controls.rs).
import {
    shimCamClamp01, shimCamNonNeg, shimCamLerp, shimCamSpeedRamp, shimCamEase, shimCamSampleCurve,
    shimCamArcLengths, shimCamArcParameter, shimCamPathTarget, shimCamLerpPose, shimCamAnimatorStep,
    shimCamOrbitBy, shimCamVertigo, shimCamShotsDuration, shimCamShotsSeek, shimCamShotAt,
    shimCamShotProgress, shimCamShotBlend, shimCamTweenStep, shimCamSpringSettled, shimCamSpringStep,
    shimCamTimelineEnd, shimCamTimelineWrap, shimCamTimelineAdvance, shimCamTimelineRemap,
    shimCamTimelineProgress, shimCamMarkerOrder, shimCamMarkerAt, shimCamPoseBlendStep, shimQuadViewSize, shimControlViewport,
} from './pkg/threers.js';
// Vector2/3/4 (src/wasm/shim_math.rs): operands and results through the scratch buffer.
import {
    v2Add, v2AddScalar, v2AddScaledVector, v2Sub, v2SubScalar, v2Multiply, v2MultiplyScalar,
    v2DivideScalar, v2Min, v2Max, v2Clamp, v2ClampScalar, v2ClampLength, v2Floor, v2Ceil, v2Round,
    v2RoundToZero, v2Negate, v2Dot, v2LengthSq, v2Length, v2ManhattanLength, v2Normalize, v2SetLength,
    v2Lerp, v2Divide, v2ApplyMatrix3, v2Cross, v2Angle, v2AngleTo, v2DistanceTo, v2DistanceToSquared,
    v2ManhattanDistanceTo, v2RotateAround,
    v3Add, v3AddScalar, v3AddScaledVector, v3Sub, v3SubScalar, v3Multiply, v3MultiplyScalar,
    v3DivideScalar, v3Min, v3Max, v3Clamp, v3ClampScalar, v3ClampLength, v3Floor, v3Ceil, v3Round,
    v3RoundToZero, v3Negate, v3Dot, v3LengthSq, v3Length, v3ManhattanLength, v3Normalize, v3SetLength,
    v3Lerp, v3Divide, v3ApplyMatrix3, v3ApplyNormalMatrix, v3ApplyMatrix4, v3ApplyQuaternion,
    v3TransformDirection, v3Cross, v3ProjectOnVector, v3ProjectOnPlane, v3Reflect, v3AngleTo,
    v3DistanceTo, v3DistanceToSquared, v3ManhattanDistanceTo, v3SetFromSphericalCoords,
    v3SetFromCylindricalCoords, v3SetFromMatrixScale, v3RandomDirection,
    v4Add, v4AddScalar, v4AddScaledVector, v4Sub, v4SubScalar, v4Multiply, v4MultiplyScalar,
    v4DivideScalar, v4Min, v4Max, v4Clamp, v4ClampScalar, v4ClampLength, v4Floor, v4Ceil, v4Round,
    v4RoundToZero, v4Negate, v4Dot, v4LengthSq, v4Length, v4ManhattanLength, v4Normalize, v4SetLength,
    v4Lerp, v4ApplyMatrix4, v4SetAxisAngleFromQuaternion, v4SetAxisAngleFromRotationMatrix,
} from './pkg/threers.js';
import {
    // Euler, Quaternion, Matrix3, Matrix4, MathUtils (src/wasm/shim_math.rs)
    eulerSetFromRotationMatrix, eulerSetFromQuaternion,
    quatSetFromEuler, quatSetFromAxisAngle, quatSetFromRotationMatrix, quatSetFromUnitVectors,
    quatAngleTo, quatRotateTowards, quatConjugate, quatNormalize, quatMultiply, quatSlerp,
    quatSlerpFlat, quatRandom, v4Dot as _qDot, v4LengthSq as _qLengthSq, v4Length as _qLength,
    m3Multiply, m3MultiplyScalar, m3Determinant, m3Invert, m3GetNormalMatrix, m3SetUvTransform,
    m3MakeRotation, m3Scale, m3Rotate, m3Translate, m3Equals, m4Equals,
    m4Multiply, m4MultiplyScalar, m4Determinant, m4Invert, m4Compose, m4Decompose,
    m4MakeRotationFromQuaternion, m4MakeRotationFromEuler, m4LookAt, m4ExtractRotation, m4Scale,
    m4GetMaxScaleOnAxis, m4MakeRotationX, m4MakeRotationY, m4MakeRotationZ, m4MakeRotationAxis,
    m4MakePerspective, m4MakePerspectiveFov, m4MakeOrthographic,
    mathUtilsClamp, mathUtilsEuclideanModulo, mathUtilsMapLinear, mathUtilsInverseLerp, mathUtilsLerp,
    mathUtilsDamp, mathUtilsPingpong, mathUtilsSmoothstep, mathUtilsSmootherstep, mathUtilsRandInt,
    mathUtilsRandFloat, mathUtilsRandFloatSpread, mathUtilsDegToRad, mathUtilsRadToDeg,
    mathUtilsIsPowerOfTwo, mathUtilsCeilPowerOfTwo, mathUtilsFloorPowerOfTwo, mathUtilsSeededRandom,
    mathUtilsSeedUuid, mathUtilsGenerateUuid, mathUtilsSetQuaternionFromProperEuler,
} from './pkg/threers.js';
import {
    // Skeleton, SkinnedMesh, InstancedMesh, Line, LOD, Particles, SoftBody
    // (src/wasm/shim_object3d.rs, src/three_shim/object3d/kinds.rs)
    shimSkeletonInvertAll, shimSkeletonLocals, shimSkeletonBoneMatrices, shimSkinNormalizeWeights,
    shimSkinBindInverse, shimSkinApplyBoneTransform, shimInstanceIdentities, shimInstanceDrawCount,
    shimInstancedBoundingBox, shimInstancedBoundingSphere, shimLineDistances, shimLineSegmentDistances,
    shimLodInsert, shimLodCameraDistance, shimLodSentLevels, shimLodReadBack, shimParticlesPreset, shimSoftBodyEdges,
} from './pkg/threers.js';
import {
    // Object3D and Layers (src/wasm/shim_object3d.rs)
    object3dWorldBuffer, object3dWorldCapacity, object3dWorldLength, object3dWorldAncestors, object3dWorldChildStarts,
    object3dUpdateWorldMatrices, object3dApplyMatrix4, object3dAttach, object3dApplyQuaternion,
    object3dRotateOnAxis, object3dRotateOnWorldAxis, object3dTranslateOnAxis, object3dLocalToWorld,
    object3dWorldToLocal, object3dLookAt, object3dWorldQuaternion, object3dWorldScale,
    object3dWorldDirection, layersSet, layersEnable, layersToggle, layersDisable, layersTest,
    layersIsEnabled, object3dJsonKeys, object3dJsonLibraries, object3dJsonLibraryKeys, object3dJsonMetadata,
} from './pkg/threers.js';
// Bindings that exist only when the wasm bundle was built with the matching
// Cargo feature. A named import of one of these would fail at load time for
// every build that lacks it, taking the whole shim with it, so they are looked
// up on the namespace instead.
import * as _optionalExports from './pkg/threers.js';
// Exports only some builds have (soft bodies, XR, …), looked up at run time.
// A plain copy of the namespace: bundlers check member reads on a namespace
// object, and warned about every one a smaller build leaves out.
const _optional = { ..._optionalExports };
import {
    BrowserVideoFormat,
    VideoEncodeWorker,
    VideoExportError,
    VideoExportErrorCode,
    VideoExportEvent,
    VideoExportProgressEvent,
    VideoExporter,
    VideoExportResult,
    VideoFormat,
    alignVideoSize,
    assertVideoExportAvailable,
    downloadVideoBytes,
    emitProgress,
    encodeAndDownloadVideoFrames,
    encodeApngRgba as _encodeApngRgba,
    encodeGifRgba as _encodeGifRgba,
    encodeVideoFrames,
    encodeVideoFramesInWorker,
    encodeWebmRgba as _encodeWebmRgba,
    formatBytes,
    formatVideoProgress,
    isVideoExportAvailable,
    parseVideoFormat,
    videoFilename,
    videoMimeType,
} from './video-export.js';

export {
    BrowserVideoFormat,
    VideoEncodeWorker,
    VideoExportError,
    VideoExportErrorCode,
    VideoExportEvent,
    VideoExportProgressEvent,
    VideoExporter,
    VideoExportResult,
    VideoFormat,
    alignVideoSize,
    assertVideoExportAvailable,
    downloadVideoBytes,
    emitProgress,
    encodeAndDownloadVideoFrames,
    encodeVideoFrames,
    encodeVideoFramesInWorker,
    formatBytes,
    formatVideoProgress,
    isVideoExportAvailable,
    parseVideoFormat,
    videoFilename,
    videoMimeType,
};

/** Present when wasm was built with `--features native-codec` (throws if missing). */
export const encodeGifRgba = _encodeGifRgba;
export const encodeApngRgba = _encodeApngRgba;
export const encodeWebmRgba = _encodeWebmRgba;

/** Browsers reject wgpu's legacy `maxInterStageShaderComponents` limit name. */
const STRIP_WEBGPU_LIMITS = new Set(['maxInterStageShaderComponents']);

function filterWebGpuRequiredLimits(requiredLimits) {
    if (!requiredLimits) return requiredLimits;
    const out = {};
    for (const [k, v] of Object.entries(requiredLimits)) {
        if (!STRIP_WEBGPU_LIMITS.has(k)) out[k] = v;
    }
    return out;
}

// The WebGPU objects a live device came from, held from JavaScript. The wasm
// keeps its own handles to the device, but not to `navigator.gpu` or the
// adapter, and once the garbage collector took those Chrome lost the device
// ("A valid external Instance reference no longer exists"): about a second in,
// on 6 of 10 fresh loads of a page rendering in a worker. A device leaves the
// set when it is lost or destroyed, and its adapter with it.
const _gpuKeep = new Set();
const _gpuAdapters = [];
function patchWebGpuDeviceLimits() {
    if (globalThis.__threersWebGpuPatched) return true;
    const Adapter = globalThis.GPUAdapter;
    if (!Adapter?.prototype?.requestDevice) return false;
    const orig = Adapter.prototype.requestDevice;
    Adapter.prototype.requestDevice = function (descriptor) {
        if (descriptor?.requiredLimits) {
            descriptor = {
                ...descriptor,
                requiredLimits: filterWebGpuRequiredLimits(descriptor.requiredLimits),
            };
        }
        const adapter = this;
        return orig.call(this, descriptor).then((device) => {
            const held = { gpu: globalThis.navigator?.gpu, adapter, device };
            _gpuKeep.add(held);
            device?.lost?.then?.((info) => {
                _gpuKeep.delete(held);
                // not a `dispose`: the browser took the device (a GPU reset, a driver
                // update, or a loss Chrome reports as "no external Instance
                // reference"). Nothing renders on it again; a page can listen and
                // start a new renderer (a new worker, if the old one is in use).
                if (info?.reason !== 'destroyed') {
                    console.warn('[threers] WebGPU device lost:', info?.message ?? info?.reason);
                    globalThis.dispatchEvent?.(new CustomEvent('threers:devicelost', { detail: { reason: info?.reason, message: info?.message } }));
                }
            });
            return device;
        });
    };
    // wgpu's surface query probes `rgba16float` by configuring a throwaway 1x1
    // OffscreenCanvas with the live device, and drops it. Chrome lost the device
    // when that canvas was collected, about a second in ("A valid external
    // Instance reference no longer exists"): on 13 of 34 fresh loads, and on
    // none of 20 with the probe answered here. threers never draws to an fp16 canvas, so the
    // probe is answered without touching the device (it reads as supported,
    // which only keeps `Rgba16Float` in the advertised formats).
    const Ctx = globalThis.GPUCanvasContext;
    const configure = Ctx?.prototype?.configure;
    const unconfigure = Ctx?.prototype?.unconfigure;
    if (configure) {
        const probes = new WeakSet();
        Ctx.prototype.configure = function (config) {
            const c = this.canvas;
            if (c?.width === 1 && c?.height === 1 && config?.format === 'rgba16float' && typeof OffscreenCanvas !== 'undefined' && c instanceof OffscreenCanvas) {
                probes.add(this);
                return undefined;
            }
            return configure.call(this, config);
        };
        Ctx.prototype.unconfigure = function () {
            if (probes.has(this)) return undefined;
            return unconfigure.call(this);
        };
    }
    // every adapter asked for, too (wgpu asks more than once): the last few
    const Gpu = globalThis.GPU;
    const requestAdapter = Gpu?.prototype?.requestAdapter;
    if (requestAdapter) {
        Gpu.prototype.requestAdapter = function (options) {
            return requestAdapter.call(this, options).then((adapter) => {
                if (adapter) {
                    _gpuAdapters.push({ gpu: this, adapter });
                    if (_gpuAdapters.length > 4) _gpuAdapters.shift();
                }
                return adapter;
            });
        };
    }
    globalThis.__threersWebGpuPatched = true;
    return true;
}
patchWebGpuDeviceLimits();

let _wasmReady = null;
// ---- panics ----
// A Rust panic is a wasm trap (`RuntimeError: unreachable`). Inside an async
// call it is thrown in a microtask, so the promise the caller holds never
// settles, and the instance is unusable from then on: a page that waited on
// `create` or a load hung for ever. The trap is seen here instead (thrown
// through a shim call, or uncaught on the window or worker) and every waiting
// promise rejects; later calls fail at once, saying so. A new instance needs a
// new page, or a new worker.
let _panic = null;
const _panicWaiters = new Set();
function _isWasmTrap(e) {
    return (typeof WebAssembly !== 'undefined' && e instanceof WebAssembly.RuntimeError)
        || /\bunreachable\b|panicked at/.test(String(e?.message ?? ''));
}
function _panicError() {
    return Object.assign(new Error(`threers: the wasm panicked and cannot be used again in this page or worker (${_panic?.message ?? _panic}); reload, or start a new worker`), { cause: _panic, panic: true });
}
function _onWasmTrap(e) {
    if (_panic) return;
    _panic = e;
    for (const reject of _panicWaiters) reject(_panicError());
    _panicWaiters.clear();
}
globalThis.addEventListener?.('error', (e) => { if (_isWasmTrap(e.error)) _onWasmTrap(e.error); });
globalThis.addEventListener?.('unhandledrejection', (e) => { if (_isWasmTrap(e.reason)) _onWasmTrap(e.reason); });
/// `promise`, rejected instead of left pending if the wasm panics meanwhile.
function _untilPanic(promise) {
    if (_panic) return Promise.reject(_panicError());
    return new Promise((resolve, reject) => {
        const onPanic = (err) => reject(err);
        _panicWaiters.add(onPanic);
        Promise.resolve(promise).then(
            (v) => { _panicWaiters.delete(onPanic); resolve(v); },
            (e) => { _panicWaiters.delete(onPanic); if (_isWasmTrap(e)) { _onWasmTrap(e); reject(_panicError()); } else reject(e); },
        );
    });
}
/// The trap that ended this wasm instance, or `null` while it is healthy.
export function threersPanic() { return _panic; }

/// Load and compile the wasm. `initThreers()` fetches `pkg/threers_bg.wasm`
/// next to the glue; `initThreers(url)` or `initThreers({ module_or_path })`
/// another one (a URL, a `Response`, a compiled `WebAssembly.Module`).
///
/// A URL ending in `.gz`, or `{ module_or_path, gzip: true }`, is a gzipped
/// wasm served as plain bytes (a static host that will not set
/// `Content-Encoding`): it is unpacked as it streams in, and still compiled
/// while it downloads.
///
/// A build with WebGL2's shaders translated ahead (`GLSL=1 ./web/build.sh`)
/// also fetches `threers_glsl.bin` beside the wasm, in parallel with it, and
/// installs it before any renderer is made; `{ glsl: url }` names another
/// file, `{ glsl: false }` skips it. A missing file only means every shader
/// is translated at run time, as in a build without it.
export async function initThreers(wasmUrl) {
    if (_panic) throw _panicError();
    // Waits for `GPUAdapter` only where there is WebGPU to wait for: without
    // it (Firefox, Safari on plain http, older browsers) the global never
    // appears, and this loop held every start for its full second or more.
    if (!patchWebGpuDeviceLimits() && globalThis.navigator?.gpu) {
        for (let i = 0; i < 100 && !patchWebGpuDeviceLimits(); i++) {
            await new Promise((r) => setTimeout(r, 10));
        }
    }
    if (_wasmReady) return _wasmReady;
    const opts = (wasmUrl != null && typeof wasmUrl === 'object' && !(wasmUrl instanceof URL))
        ? { ...wasmUrl }
        : { module_or_path: wasmUrl };
    const src = opts.module_or_path;
    const isUrl = typeof src === 'string' || src instanceof URL;
    if (isUrl && (opts.gzip === true || (opts.gzip !== false && /\.gz([?#]|$)/.test(String(src))))) {
        opts.module_or_path = _gunzipWasm(src);
    }
    delete opts.gzip;
    // WebGL2's GLSL recording: fetched beside the wasm where WebGL2 is all
    // there is, else when `create` turns to WebGL2 (`_glslReady`)
    _glsl.url = opts.glsl;
    _glsl.wasm = isUrl ? src : undefined;
    delete opts.glsl;
    const glFirst = !globalThis.navigator?.gpu;
    if (glFirst) _glslFetch();
    _wasmReady = glFirst ? init(opts).then(async (w) => { await _glslReady(); return w; }) : init(opts);
    // a recording build's GLSL, for web/scripts/record-glsl.mjs to collect
    if (_optional.glslTakeRecording) globalThis.__threersGlslTakeRecording = _optional.glslTakeRecording;
    return _wasmReady;
}
/// The GLSL recording of a build that installs one (`glslInstallRecording`):
/// `initThreers`'s `glsl` option, the wasm's URL, and the fetch and install,
/// each made once.
const _glsl = { url: undefined, wasm: undefined, fetched: null, installed: null, stages: 0 };
/// The recording's bytes, or `null`: at `glsl`, else beside the wasm.
function _glslFetch() {
    if (_glsl.fetched) return _glsl.fetched;
    if (!_optional.glslInstallRecording || _glsl.url === false) {
        _glsl.fetched = Promise.resolve(null);
        return _glsl.fetched;
    }
    let at = _glsl.url;
    if (at == null) {
        at = _glsl.wasm != null
            ? new URL('threers_glsl.bin', new URL(String(_glsl.wasm), globalThis.location?.href))
            : new URL('./pkg/threers_glsl.bin', import.meta.url);
    }
    _glsl.fetched = fetch(at).then((r) => r.ok ? r.arrayBuffer() : null, () => null);
    return _glsl.fetched;
}
/// Resolves when renderer `w` has no WebGL2 program left compiling
/// (`glslPendingCompiles`), checking every few milliseconds.
function _glslCompiled(w) {
    return new Promise((resolve) => {
        const check = () => (w.glslPendingCompiles() > 0 ? setTimeout(check, 4) : resolve());
        check();
    });
}
/// Installs the recording, once the wasm is ready and before a WebGL2
/// renderer is made.
function _glslReady() {
    if (!_glsl.installed) _glsl.installed = _glslInstall();
    return _glsl.installed;
}
async function _glslInstall() {
    const bytes = await _glslFetch();
    if (!bytes) return;
    try {
        _glsl.stages = _optional.glslInstallRecording(new Uint8Array(bytes));
    } catch (e) {
        console.warn(`threers: the GLSL recording was not installed (${e?.message ?? e}); WebGL2 translates every shader`);
    }
}
/// A gzipped wasm at `url` as a streaming `application/wasm` Response.
async function _gunzipWasm(url) {
    if (typeof DecompressionStream === 'undefined') throw new Error(`initThreers: ${url} is gzipped and this browser has no DecompressionStream`);
    const r = await fetch(url);
    if (!r.ok) throw new Error(`initThreers: ${url}: HTTP ${r.status}`);
    return new Response(r.body.pipeThrough(new DecompressionStream('gzip')), { headers: { 'content-type': 'application/wasm' } });
}

let _scratchView = null;
/// The `Float64Array` over the wasm scratch buffer (src/wasm/shim_abi.rs):
/// write a kernel's inputs, call it, read its outputs. Memory growth detaches
/// the old view, so take it again after any call that might allocate.
function _shimScratch() {
    if (_scratchView === null || _scratchView.byteLength === 0) {
        _scratchView = new Float64Array(shimMemory().buffer, shimScratchPtr(), shimScratchLen());
    }
    return _scratchView;
}

/// `v.x`, `v.y`[, `v.z`, `v.w`] into scratch slots `at`.. — anything shaped
/// like the vector (a Quaternion goes through `_v4Put`).
function _v2Put( s, at, v ) {
    s[ at ] = v.x;
    s[ at + 1 ] = v.y;
}
function _v3Put( s, at, v ) {
    s[ at ] = v.x;
    s[ at + 1 ] = v.y;
    s[ at + 2 ] = v.z;
}
function _v4Put( s, at, v ) {
    s[ at ] = v.x;
    s[ at + 1 ] = v.y;
    s[ at + 2 ] = v.z;
    s[ at + 3 ] = v.w;
}
/// The first `n` of `e` (a matrix's `elements`) into scratch slots `at`...
function _elementsPut( s, at, e, n ) {
    for ( let i = 0; i < n; i ++ ) s[ at + i ] = e[ i ];
}
/// A VectorN kernel's operands: the receiver `a` at slot 0, `b` at N and `c`
/// at 2N (src/wasm/shim_math.rs), each only when given.
function _v2In( a, b, c ) {
    const s = _shimScratch();
    _v2Put( s, 0, a );
    if ( b !== undefined ) _v2Put( s, 2, b );
    if ( c !== undefined ) _v2Put( s, 4, c );
}
function _v3In( a, b, c ) {
    const s = _shimScratch();
    _v3Put( s, 0, a );
    if ( b !== undefined ) _v3Put( s, 3, b );
    if ( c !== undefined ) _v3Put( s, 6, c );
}
function _v4In( a, b, c ) {
    const s = _shimScratch();
    _v4Put( s, 0, a );
    if ( b !== undefined ) _v4Put( s, 4, b );
    if ( c !== undefined ) _v4Put( s, 8, c );
}
const _VEC_KEYS = [ 'x', 'y', 'z', 'w' ];
/// The field `setComponent` / `getComponent` index `index` names in a vector
/// of `n` components; three.js's error for anything else.
function _vecKey( index, n ) {
    const key = typeof index === 'number' && index < n ? _VEC_KEYS[ index ] : undefined;
    if ( key === undefined ) throw new Error( 'index is out of range: ' + index );
    return key;
}
/// `Math.random()`: three.js draws from the JS stream, and `seedRandom`
/// replaces it.
function _jsRandom() {
    return Math.random();
}

// Material.side (exported early — csg/mesh-bvh import these by name).
export const FrontSide = 0;
export const BackSide = 1;
export const DoubleSide = 2;
// Material.depthFunc (three.js constants).
export const NeverDepth = 0;
export const AlwaysDepth = 1;
export const LessDepth = 2;
export const LessEqualDepth = 3;
export const EqualDepth = 4;
export const GreaterEqualDepth = 5;
export const GreaterDepth = 6;
export const NotEqualDepth = 7;

// three.js texture type constants (also exported on default THREE object below).
const UnsignedByteType = 1009;
const HalfFloatType = 1016;
const FloatType = 1015;

// ---- Math helpers ----
/// A wasm `WebColor` for a three.js colour argument, made at the point a
/// material, light, fog or background consumes it. A `Color` holds linear
/// working-space floats (three.js r165), which is what `WebColor`'s
/// constructor takes; a hex number or CSS string goes through `Color` so it
/// is decoded from sRGB exactly as three.js decodes it.
function _color(input) {
    if (input && input.isColor) return new WebColor(input.r, input.g, input.b);
    if (typeof input === 'number' || typeof input === 'string') {
        const c = _colorScratch.set(input);
        return new WebColor(c.r, c.g, c.b);
    }
    if (typeof input === 'object' && input && 'r' in input) return new WebColor(input.r, input.g, input.b);
    return new WebColor(1, 1, 1);
}

// ---- Color + ColorManagement: three.js r165, computed in Rust ----
// src/three_shim/color.rs holds the maths, the CSS parser and the named
// colours; src/wasm/shim_color.rs binds it. Colours stay plain `r`/`g`/`b`
// fields here, and results come back through the scratch buffer's slots 0..3.
const _CM_SRGB = 'srgb';
/// `target.r/g/b` from scratch slots 0..3.
function _rgbFromScratch( target ) {
    const s = _shimScratch();
    target.r = s[ 0 ];
    target.g = s[ 1 ];
    target.b = s[ 2 ];
    return target;
}
/// three.js r165 `ColorManagement`; its state lives in Rust too, where the
/// colour kernels read it.
export const ColorManagement = {
    _enabled: true,
    _workingColorSpace: 'srgb-linear',
    get enabled() {
        return this._enabled;
    },
    set enabled( value ) {
        shimColorManagementSetEnabled( value !== false );
        this._enabled = value;
    },
    get workingColorSpace() {
        return this._workingColorSpace;
    },
    set workingColorSpace( colorSpace ) {
        shimColorManagementSetWorking( colorSpace );
        this._workingColorSpace = colorSpace;
    },
    convert: function ( color, sourceColorSpace, targetColorSpace ) {
        shimColorConvert( color.r, color.g, color.b, sourceColorSpace, targetColorSpace );
        return _rgbFromScratch( color );
    },
    fromWorkingColorSpace: function ( color, targetColorSpace ) {
        shimColorWorking( color.r, color.g, color.b, targetColorSpace, false );
        return _rgbFromScratch( color );
    },
    toWorkingColorSpace: function ( color, sourceColorSpace ) {
        shimColorWorking( color.r, color.g, color.b, sourceColorSpace, true );
        return _rgbFromScratch( color );
    },
    getPrimaries: function ( colorSpace ) {
        return shimColorSpaceInfo( colorSpace, false );
    },
    getTransfer: function ( colorSpace ) {
        return shimColorSpaceInfo( colorSpace, true );
    },
};

let _colorNames = null;
/// three.js r165 `Color`: linear working-space floats in `r`/`g`/`b`; hex and
/// CSS inputs are sRGB and decoded on the way in, `getHex`/`getStyle` encode.
/// A plain value type — no wasm state. Materials, lights, fog and
/// backgrounds read `r`/`g`/`b` when they consume it (see `_color`).
export class Color {
    constructor( r, g, b ) {
        this.isColor = true;
        this.r = 1;
        this.g = 1;
        this.b = 1;
        return this.set( r, g, b );
    }
    /// The named colours (name → hex), from Rust on first use.
    static get NAMES() {
        _colorNames ??= shimColorNames();
        return _colorNames;
    }
    set( r, g, b ) {
        // Components, or r is THREE.Color, hex or string.
        if ( g !== undefined || b !== undefined ) return this.setRGB( r, g, b );
        if ( r?.isColor ) return this.copy( r );
        if ( typeof r === 'number' ) return this.setHex( r );
        if ( typeof r === 'string' ) return this.setStyle( r );
        return this;
    }
    setScalar( scalar ) {
        this.r = scalar;
        this.g = scalar;
        this.b = scalar;
        return this;
    }
    setHex( hex, colorSpace = _CM_SRGB ) {
        shimColorSetHex( hex, colorSpace );
        return _rgbFromScratch( this );
    }
    setRGB( r, g, b, colorSpace = ColorManagement.workingColorSpace ) {
        shimColorWorking( r, g, b, colorSpace, true );
        return _rgbFromScratch( this );
    }
    setHSL( h, s, l, colorSpace = ColorManagement.workingColorSpace ) {
        shimColorSetHSL( h, s, l, colorSpace );
        return _rgbFromScratch( this );
    }
    /// Also the rest of CSS Color 4 (`hwb`, `lab`, `oklch`, `color()`,
    /// `#rgba`, …) where three.js's own parser gives up, as `WebColor.fromCss`
    /// reads it (linear RGB).
    setStyle( style, colorSpace = _CM_SRGB ) {
        shimColorSetStyle( style, this.r, this.g, this.b, colorSpace );
        return _rgbFromScratch( this );
    }
    setColorName( style, colorSpace = _CM_SRGB ) {
        shimColorSetColorName( style, this.r, this.g, this.b, colorSpace );
        return _rgbFromScratch( this );
    }
    clone() {
        return new this.constructor( this.r, this.g, this.b );
    }
    copy( color ) {
        this.r = color.r;
        this.g = color.g;
        this.b = color.b;
        return this;
    }
    copySRGBToLinear( color ) {
        shimColorTransfer( color.r, color.g, color.b, true );
        return _rgbFromScratch( this );
    }
    copyLinearToSRGB( color ) {
        shimColorTransfer( color.r, color.g, color.b, false );
        return _rgbFromScratch( this );
    }
    convertSRGBToLinear() {
        return this.copySRGBToLinear( this );
    }
    convertLinearToSRGB() {
        return this.copyLinearToSRGB( this );
    }
    getHex( colorSpace = _CM_SRGB ) {
        return shimColorGetHex( this.r, this.g, this.b, colorSpace );
    }
    getHexString( colorSpace = _CM_SRGB ) {
        return shimColorGetHexString( this.r, this.g, this.b, colorSpace );
    }
    getHSL( target, colorSpace = ColorManagement.workingColorSpace ) {
        shimColorGetHSL( this.r, this.g, this.b, colorSpace );
        const s = _shimScratch();
        target.h = s[ 0 ];
        target.s = s[ 1 ];
        target.l = s[ 2 ];
        return target;
    }
    getRGB( target, colorSpace = ColorManagement.workingColorSpace ) {
        shimColorWorking( this.r, this.g, this.b, colorSpace, false );
        return _rgbFromScratch( target );
    }
    getStyle( colorSpace = _CM_SRGB ) {
        return shimColorGetStyle( this.r, this.g, this.b, colorSpace );
    }
    offsetHSL( h, s, l ) {
        shimColorOffsetHSL( this.r, this.g, this.b, h, s, l );
        return _rgbFromScratch( this );
    }
    add( color ) {
        shimColorCombine( this.r, this.g, this.b, color.r, color.g, color.b, 0 );
        return _rgbFromScratch( this );
    }
    addColors( color1, color2 ) {
        shimColorCombine( color1.r, color1.g, color1.b, color2.r, color2.g, color2.b, 0 );
        return _rgbFromScratch( this );
    }
    addScalar( s ) {
        shimColorScalar( this.r, this.g, this.b, s, false );
        return _rgbFromScratch( this );
    }
    sub( color ) {
        shimColorCombine( this.r, this.g, this.b, color.r, color.g, color.b, 1 );
        return _rgbFromScratch( this );
    }
    multiply( color ) {
        shimColorCombine( this.r, this.g, this.b, color.r, color.g, color.b, 2 );
        return _rgbFromScratch( this );
    }
    multiplyScalar( s ) {
        shimColorScalar( this.r, this.g, this.b, s, true );
        return _rgbFromScratch( this );
    }
    lerp( color, alpha ) {
        shimColorLerp( this.r, this.g, this.b, color.r, color.g, color.b, alpha );
        return _rgbFromScratch( this );
    }
    lerpColors( color1, color2, alpha ) {
        shimColorLerp( color1.r, color1.g, color1.b, color2.r, color2.g, color2.b, alpha );
        return _rgbFromScratch( this );
    }
    lerpHSL( color, alpha ) {
        shimColorLerpHSL( this.r, this.g, this.b, color.r, color.g, color.b, alpha );
        return _rgbFromScratch( this );
    }
    setFromVector3( v ) {
        this.r = v.x;
        this.g = v.y;
        this.b = v.z;
        return this;
    }
    applyMatrix3( m ) {
        const e = m.elements, s = _shimScratch();
        s[ 0 ] = e[ 0 ]; s[ 1 ] = e[ 1 ]; s[ 2 ] = e[ 2 ];
        s[ 3 ] = e[ 3 ]; s[ 4 ] = e[ 4 ]; s[ 5 ] = e[ 5 ];
        s[ 6 ] = e[ 6 ]; s[ 7 ] = e[ 7 ]; s[ 8 ] = e[ 8 ];
        shimColorApplyMatrix3( this.r, this.g, this.b );
        return _rgbFromScratch( this );
    }
    equals( c ) {
        return ( c.r === this.r ) && ( c.g === this.g ) && ( c.b === this.b );
    }
    fromArray( array, offset = 0 ) {
        this.r = array[ offset ];
        this.g = array[ offset + 1 ];
        this.b = array[ offset + 2 ];
        return this;
    }
    toArray( array = [], offset = 0 ) {
        array[ offset ] = this.r;
        array[ offset + 1 ] = this.g;
        array[ offset + 2 ] = this.b;
        return array;
    }
    fromBufferAttribute( attribute, index ) {
        this.r = attribute.getX( index );
        this.g = attribute.getY( index );
        this.b = attribute.getZ( index );
        return this;
    }
    toJSON() {
        return this.getHex();
    }
    *[ Symbol.iterator ]() {
        yield this.r;
        yield this.g;
        yield this.b;
    }
}
const _colorScratch = /*@__PURE__*/ new Color();

// ---- Math value types: three.js r165, pure JavaScript ----
// Vector2/3/4, Matrix3, Box2/3, Sphere, Ray, Plane, Triangle, Frustum,
// Spherical, Cylindrical and Line3 are three.js r165's own code, so their
// results are three.js's to the last bit. Their module-level scratch values
// sit together after Line3. Only what needs scene data — a geometry's or an
// object's bounds — goes to Rust (`src/wasm/math.rs`).
export class Vector2 {
    constructor( x = 0, y = 0 ) {
        Vector2.prototype.isVector2 = true;
        this.x = x;
        this.y = y;
    }
    get width() {
        return this.x;
    }
    set width( value ) {
        this.x = value;
    }
    get height() {
        return this.y;
    }
    set height( value ) {
        this.y = value;
    }
    set( x, y ) {
        this.x = x;
        this.y = y;
        return this;
    }
    setScalar( scalar ) {
        this.x = scalar;
        this.y = scalar;
        return this;
    }
    setX( x ) {
        this.x = x;
        return this;
    }
    setY( y ) {
        this.y = y;
        return this;
    }
    setComponent( index, value ) {
        this[ _vecKey( index, 2 ) ] = value;
        return this;
    }
    getComponent( index ) {
        return this[ _vecKey( index, 2 ) ];
    }
    clone() {
        return new this.constructor( this.x, this.y );
    }
    copy( v ) {
        this.x = v.x;
        this.y = v.y;
        return this;
    }
    add( v ) {
        _v2In( this, v );
        v2Add();
        return this._fromScratch();
    }
    addScalar( s ) {
        _v2In( this );
        v2AddScalar( s );
        return this._fromScratch();
    }
    addVectors( a, b ) {
        _v2In( a, b );
        v2Add();
        return this._fromScratch();
    }
    addScaledVector( v, s ) {
        _v2In( this, v );
        v2AddScaledVector( s );
        return this._fromScratch();
    }
    sub( v ) {
        _v2In( this, v );
        v2Sub();
        return this._fromScratch();
    }
    subScalar( s ) {
        _v2In( this );
        v2SubScalar( s );
        return this._fromScratch();
    }
    subVectors( a, b ) {
        _v2In( a, b );
        v2Sub();
        return this._fromScratch();
    }
    multiply( v ) {
        _v2In( this, v );
        v2Multiply();
        return this._fromScratch();
    }
    multiplyScalar( scalar ) {
        _v2In( this );
        v2MultiplyScalar( scalar );
        return this._fromScratch();
    }
    divide( v ) {
        _v2In( this, v );
        v2Divide();
        return this._fromScratch();
    }
    divideScalar( scalar ) {
        _v2In( this );
        v2DivideScalar( scalar );
        return this._fromScratch();
    }
    applyMatrix3( m ) {
        _v2In( this );
        _elementsPut( _shimScratch(), 2, m.elements, 9 );
        v2ApplyMatrix3();
        return this._fromScratch();
    }
    min( v ) {
        _v2In( this, v );
        v2Min();
        return this._fromScratch();
    }
    max( v ) {
        _v2In( this, v );
        v2Max();
        return this._fromScratch();
    }
    clamp( min, max ) {
        // assumes min < max, componentwise
        _v2In( this, min, max );
        v2Clamp();
        return this._fromScratch();
    }
    clampScalar( minVal, maxVal ) {
        _v2In( this );
        v2ClampScalar( minVal, maxVal );
        return this._fromScratch();
    }
    clampLength( min, max ) {
        _v2In( this );
        v2ClampLength( min, max );
        return this._fromScratch();
    }
    floor() {
        _v2In( this );
        v2Floor();
        return this._fromScratch();
    }
    ceil() {
        _v2In( this );
        v2Ceil();
        return this._fromScratch();
    }
    round() {
        _v2In( this );
        v2Round();
        return this._fromScratch();
    }
    roundToZero() {
        _v2In( this );
        v2RoundToZero();
        return this._fromScratch();
    }
    negate() {
        _v2In( this );
        v2Negate();
        return this._fromScratch();
    }
    dot( v ) {
        _v2In( this, v );
        return v2Dot();
    }
    cross( v ) {
        _v2In( this, v );
        return v2Cross();
    }
    lengthSq() {
        _v2In( this );
        return v2LengthSq();
    }
    length() {
        _v2In( this );
        return v2Length();
    }
    manhattanLength() {
        _v2In( this );
        return v2ManhattanLength();
    }
    normalize() {
        _v2In( this );
        v2Normalize();
        return this._fromScratch();
    }
    angle() {
        // computes the angle in radians with respect to the positive x-axis
        _v2In( this );
        return v2Angle();
    }
    angleTo( v ) {
        _v2In( this, v );
        return v2AngleTo();
    }
    distanceTo( v ) {
        _v2In( this, v );
        return v2DistanceTo();
    }
    distanceToSquared( v ) {
        _v2In( this, v );
        return v2DistanceToSquared();
    }
    manhattanDistanceTo( v ) {
        _v2In( this, v );
        return v2ManhattanDistanceTo();
    }
    setLength( length ) {
        _v2In( this );
        v2SetLength( length );
        return this._fromScratch();
    }
    lerp( v, alpha ) {
        _v2In( this, v );
        v2Lerp( alpha );
        return this._fromScratch();
    }
    lerpVectors( v1, v2, alpha ) {
        _v2In( v1, v2 );
        v2Lerp( alpha );
        return this._fromScratch();
    }
    equals( v ) {
        return ( ( v.x === this.x ) && ( v.y === this.y ) );
    }
    fromArray( array, offset = 0 ) {
        this.x = array[ offset ];
        this.y = array[ offset + 1 ];
        return this;
    }
    toArray( array = [], offset = 0 ) {
        array[ offset ] = this.x;
        array[ offset + 1 ] = this.y;
        return array;
    }
    fromBufferAttribute( attribute, index ) {
        this.x = attribute.getX( index );
        this.y = attribute.getY( index );
        return this;
    }
    rotateAround( center, angle ) {
        _v2In( this, center );
        v2RotateAround( angle );
        return this._fromScratch();
    }
    random() {
        this.x = _jsRandom();
        this.y = _jsRandom();
        return this;
    }
    *[ Symbol.iterator ]() {
        yield this.x;
        yield this.y;
    }
    /// x and y from scratch slots 0..2, where the kernels leave their result.
    _fromScratch() {
        const s = _shimScratch();
        this.x = s[ 0 ];
        this.y = s[ 1 ];
        return this;
    }
    /// The wasm `WebVector2` — for the bindings that take one.
    _w() { return new WebVector2(this.x, this.y); }
}
export class Vector3 {
    constructor( x = 0, y = 0, z = 0 ) {
        Vector3.prototype.isVector3 = true;
        this.x = x;
        this.y = y;
        this.z = z;
    }
    set( x, y, z ) {
        if ( z === undefined ) z = this.z; // sprite.scale.set(x,y)
        this.x = x;
        this.y = y;
        this.z = z;
        return this;
    }
    setScalar( scalar ) {
        this.x = scalar;
        this.y = scalar;
        this.z = scalar;
        return this;
    }
    setX( x ) {
        this.x = x;
        return this;
    }
    setY( y ) {
        this.y = y;
        return this;
    }
    setZ( z ) {
        this.z = z;
        return this;
    }
    setComponent( index, value ) {
        this[ _vecKey( index, 3 ) ] = value;
        return this;
    }
    getComponent( index ) {
        return this[ _vecKey( index, 3 ) ];
    }
    clone() {
        return new this.constructor( this.x, this.y, this.z );
    }
    copy( v ) {
        this.x = v.x;
        this.y = v.y;
        this.z = v.z;
        return this;
    }
    add( v ) {
        _v3In( this, v );
        v3Add();
        return this._fromScratch();
    }
    addScalar( s ) {
        _v3In( this );
        v3AddScalar( s );
        return this._fromScratch();
    }
    addVectors( a, b ) {
        _v3In( a, b );
        v3Add();
        return this._fromScratch();
    }
    addScaledVector( v, s ) {
        _v3In( this, v );
        v3AddScaledVector( s );
        return this._fromScratch();
    }
    sub( v ) {
        _v3In( this, v );
        v3Sub();
        return this._fromScratch();
    }
    subScalar( s ) {
        _v3In( this );
        v3SubScalar( s );
        return this._fromScratch();
    }
    subVectors( a, b ) {
        _v3In( a, b );
        v3Sub();
        return this._fromScratch();
    }
    multiply( v ) {
        _v3In( this, v );
        v3Multiply();
        return this._fromScratch();
    }
    multiplyScalar( scalar ) {
        _v3In( this );
        v3MultiplyScalar( scalar );
        return this._fromScratch();
    }
    multiplyVectors( a, b ) {
        _v3In( a, b );
        v3Multiply();
        return this._fromScratch();
    }
    applyEuler( euler ) {
        return this.applyQuaternion( _v3_quaternion.setFromEuler( euler ) );
    }
    applyAxisAngle( axis, angle ) {
        return this.applyQuaternion( _v3_quaternion.setFromAxisAngle( axis, angle ) );
    }
    applyMatrix3( m ) {
        _v3In( this );
        _elementsPut( _shimScratch(), 3, m.elements, 9 );
        v3ApplyMatrix3();
        return this._fromScratch();
    }
    applyNormalMatrix( m ) {
        _v3In( this );
        _elementsPut( _shimScratch(), 3, m.elements, 9 );
        v3ApplyNormalMatrix();
        return this._fromScratch();
    }
    applyMatrix4( m ) {
        _v3In( this );
        _elementsPut( _shimScratch(), 3, m.elements, 16 );
        v3ApplyMatrix4();
        return this._fromScratch();
    }
    applyQuaternion( q ) {
        // quaternion q is assumed to have unit length
        _v3In( this );
        _v4Put( _shimScratch(), 3, q );
        v3ApplyQuaternion();
        return this._fromScratch();
    }
    project( camera ) {
        return this.applyMatrix4( camera.matrixWorldInverse ).applyMatrix4( camera.projectionMatrix );
    }
    unproject( camera ) {
        return this.applyMatrix4( camera.projectionMatrixInverse ).applyMatrix4( camera.matrixWorld );
    }
    transformDirection( m ) {
        // input: THREE.Matrix4 affine matrix
        // vector interpreted as a direction
        _v3In( this );
        _elementsPut( _shimScratch(), 3, m.elements, 16 );
        v3TransformDirection();
        return this._fromScratch();
    }
    divide( v ) {
        _v3In( this, v );
        v3Divide();
        return this._fromScratch();
    }
    divideScalar( scalar ) {
        _v3In( this );
        v3DivideScalar( scalar );
        return this._fromScratch();
    }
    min( v ) {
        _v3In( this, v );
        v3Min();
        return this._fromScratch();
    }
    max( v ) {
        _v3In( this, v );
        v3Max();
        return this._fromScratch();
    }
    clamp( min, max ) {
        // assumes min < max, componentwise
        _v3In( this, min, max );
        v3Clamp();
        return this._fromScratch();
    }
    clampScalar( minVal, maxVal ) {
        _v3In( this );
        v3ClampScalar( minVal, maxVal );
        return this._fromScratch();
    }
    clampLength( min, max ) {
        _v3In( this );
        v3ClampLength( min, max );
        return this._fromScratch();
    }
    floor() {
        _v3In( this );
        v3Floor();
        return this._fromScratch();
    }
    ceil() {
        _v3In( this );
        v3Ceil();
        return this._fromScratch();
    }
    round() {
        _v3In( this );
        v3Round();
        return this._fromScratch();
    }
    roundToZero() {
        _v3In( this );
        v3RoundToZero();
        return this._fromScratch();
    }
    negate() {
        _v3In( this );
        v3Negate();
        return this._fromScratch();
    }
    dot( v ) {
        _v3In( this, v );
        return v3Dot();
    }
    // TODO lengthSquared?
    lengthSq() {
        _v3In( this );
        return v3LengthSq();
    }
    length() {
        _v3In( this );
        return v3Length();
    }
    manhattanLength() {
        _v3In( this );
        return v3ManhattanLength();
    }
    normalize() {
        _v3In( this );
        v3Normalize();
        return this._fromScratch();
    }
    setLength( length ) {
        _v3In( this );
        v3SetLength( length );
        return this._fromScratch();
    }
    lerp( v, alpha ) {
        _v3In( this, v );
        v3Lerp( alpha );
        return this._fromScratch();
    }
    lerpVectors( v1, v2, alpha ) {
        _v3In( v1, v2 );
        v3Lerp( alpha );
        return this._fromScratch();
    }
    cross( v ) {
        return this.crossVectors( this, v );
    }
    crossVectors( a, b ) {
        _v3In( a, b );
        v3Cross();
        return this._fromScratch();
    }
    projectOnVector( v ) {
        _v3In( this, v );
        v3ProjectOnVector();
        return this._fromScratch();
    }
    projectOnPlane( planeNormal ) {
        _v3In( this, planeNormal );
        v3ProjectOnPlane();
        return this._fromScratch();
    }
    reflect( normal ) {
        // reflect incident vector off plane orthogonal to normal
        // normal is assumed to have unit length
        _v3In( this, normal );
        v3Reflect();
        return this._fromScratch();
    }
    angleTo( v ) {
        _v3In( this, v );
        return v3AngleTo();
    }
    distanceTo( v ) {
        _v3In( this, v );
        return v3DistanceTo();
    }
    distanceToSquared( v ) {
        _v3In( this, v );
        return v3DistanceToSquared();
    }
    manhattanDistanceTo( v ) {
        _v3In( this, v );
        return v3ManhattanDistanceTo();
    }
    setFromSpherical( s ) {
        return this.setFromSphericalCoords( s.radius, s.phi, s.theta );
    }
    setFromSphericalCoords( radius, phi, theta ) {
        v3SetFromSphericalCoords( radius, phi, theta );
        return this._fromScratch();
    }
    setFromCylindrical( c ) {
        return this.setFromCylindricalCoords( c.radius, c.theta, c.y );
    }
    setFromCylindricalCoords( radius, theta, y ) {
        v3SetFromCylindricalCoords( radius, theta, y );
        return this._fromScratch();
    }
    setFromMatrixPosition( m ) {
        const e = m.elements;
        this.x = e[ 12 ];
        this.y = e[ 13 ];
        this.z = e[ 14 ];
        return this;
    }
    setFromMatrixScale( m ) {
        _elementsPut( _shimScratch(), 0, m.elements, 16 );
        v3SetFromMatrixScale();
        return this._fromScratch();
    }
    setFromMatrixColumn( m, index ) {
        return this.fromArray( m.elements, index * 4 );
    }
    setFromMatrix3Column( m, index ) {
        return this.fromArray( m.elements, index * 3 );
    }
    setFromEuler( e ) {
        this.x = e._x;
        this.y = e._y;
        this.z = e._z;
        return this;
    }
    setFromColor( c ) {
        this.x = c.r;
        this.y = c.g;
        this.z = c.b;
        return this;
    }
    equals( v ) {
        return ( ( v.x === this.x ) && ( v.y === this.y ) && ( v.z === this.z ) );
    }
    fromArray( array, offset = 0 ) {
        this.x = array[ offset ];
        this.y = array[ offset + 1 ];
        this.z = array[ offset + 2 ];
        return this;
    }
    toArray( array = [], offset = 0 ) {
        array[ offset ] = this.x;
        array[ offset + 1 ] = this.y;
        array[ offset + 2 ] = this.z;
        return array;
    }
    fromBufferAttribute( attribute, index ) {
        this.x = attribute.getX( index );
        this.y = attribute.getY( index );
        this.z = attribute.getZ( index );
        return this;
    }
    random() {
        this.x = _jsRandom();
        this.y = _jsRandom();
        this.z = _jsRandom();
        return this;
    }
    randomDirection() {
        // https://mathworld.wolfram.com/SpherePointPicking.html
        const u1 = _jsRandom();
        const u2 = _jsRandom();
        v3RandomDirection( u1, u2 );
        return this._fromScratch();
    }
    *[ Symbol.iterator ]() {
        yield this.x;
        yield this.y;
        yield this.z;
    }
    /// x, y and z from scratch slots 0..3, where the kernels leave their result.
    _fromScratch() {
        const s = _shimScratch();
        this.x = s[ 0 ];
        this.y = s[ 1 ];
        this.z = s[ 2 ];
        return this;
    }
    /// The wasm `WebVector3` — for the bindings that take one.
    _w() { return new WebVector3(this.x, this.y, this.z); }
}
export class Vector4 {
    constructor( x = 0, y = 0, z = 0, w = 1 ) {
        Vector4.prototype.isVector4 = true;
        this.x = x;
        this.y = y;
        this.z = z;
        this.w = w;
    }
    get width() {
        return this.z;
    }
    set width( value ) {
        this.z = value;
    }
    get height() {
        return this.w;
    }
    set height( value ) {
        this.w = value;
    }
    set( x, y, z, w ) {
        this.x = x;
        this.y = y;
        this.z = z;
        this.w = w;
        return this;
    }
    setScalar( scalar ) {
        this.x = scalar;
        this.y = scalar;
        this.z = scalar;
        this.w = scalar;
        return this;
    }
    setX( x ) {
        this.x = x;
        return this;
    }
    setY( y ) {
        this.y = y;
        return this;
    }
    setZ( z ) {
        this.z = z;
        return this;
    }
    setW( w ) {
        this.w = w;
        return this;
    }
    setComponent( index, value ) {
        this[ _vecKey( index, 4 ) ] = value;
        return this;
    }
    getComponent( index ) {
        return this[ _vecKey( index, 4 ) ];
    }
    clone() {
        return new this.constructor( this.x, this.y, this.z, this.w );
    }
    copy( v ) {
        this.x = v.x;
        this.y = v.y;
        this.z = v.z;
        this.w = ( v.w !== undefined ) ? v.w : 1;
        return this;
    }
    add( v ) {
        _v4In( this, v );
        v4Add();
        return this._fromScratch();
    }
    addScalar( s ) {
        _v4In( this );
        v4AddScalar( s );
        return this._fromScratch();
    }
    addVectors( a, b ) {
        _v4In( a, b );
        v4Add();
        return this._fromScratch();
    }
    addScaledVector( v, s ) {
        _v4In( this, v );
        v4AddScaledVector( s );
        return this._fromScratch();
    }
    sub( v ) {
        _v4In( this, v );
        v4Sub();
        return this._fromScratch();
    }
    subScalar( s ) {
        _v4In( this );
        v4SubScalar( s );
        return this._fromScratch();
    }
    subVectors( a, b ) {
        _v4In( a, b );
        v4Sub();
        return this._fromScratch();
    }
    multiply( v ) {
        _v4In( this, v );
        v4Multiply();
        return this._fromScratch();
    }
    multiplyScalar( scalar ) {
        _v4In( this );
        v4MultiplyScalar( scalar );
        return this._fromScratch();
    }
    applyMatrix4( m ) {
        _v4In( this );
        _elementsPut( _shimScratch(), 4, m.elements, 16 );
        v4ApplyMatrix4();
        return this._fromScratch();
    }
    divideScalar( scalar ) {
        _v4In( this );
        v4DivideScalar( scalar );
        return this._fromScratch();
    }
    setAxisAngleFromQuaternion( q ) {
        // q is assumed to be normalized
        _v4In( q );
        v4SetAxisAngleFromQuaternion();
        return this._fromScratch();
    }
    setAxisAngleFromRotationMatrix( m ) {
        // assumes the upper 3x3 of m is a pure rotation matrix (i.e, unscaled)
        _elementsPut( _shimScratch(), 0, m.elements, 16 );
        v4SetAxisAngleFromRotationMatrix();
        return this._fromScratch();
    }
    min( v ) {
        _v4In( this, v );
        v4Min();
        return this._fromScratch();
    }
    max( v ) {
        _v4In( this, v );
        v4Max();
        return this._fromScratch();
    }
    clamp( min, max ) {
        // assumes min < max, componentwise
        _v4In( this, min, max );
        v4Clamp();
        return this._fromScratch();
    }
    clampScalar( minVal, maxVal ) {
        _v4In( this );
        v4ClampScalar( minVal, maxVal );
        return this._fromScratch();
    }
    clampLength( min, max ) {
        _v4In( this );
        v4ClampLength( min, max );
        return this._fromScratch();
    }
    floor() {
        _v4In( this );
        v4Floor();
        return this._fromScratch();
    }
    ceil() {
        _v4In( this );
        v4Ceil();
        return this._fromScratch();
    }
    round() {
        _v4In( this );
        v4Round();
        return this._fromScratch();
    }
    roundToZero() {
        _v4In( this );
        v4RoundToZero();
        return this._fromScratch();
    }
    negate() {
        _v4In( this );
        v4Negate();
        return this._fromScratch();
    }
    dot( v ) {
        _v4In( this, v );
        return v4Dot();
    }
    lengthSq() {
        _v4In( this );
        return v4LengthSq();
    }
    length() {
        _v4In( this );
        return v4Length();
    }
    manhattanLength() {
        _v4In( this );
        return v4ManhattanLength();
    }
    normalize() {
        _v4In( this );
        v4Normalize();
        return this._fromScratch();
    }
    setLength( length ) {
        _v4In( this );
        v4SetLength( length );
        return this._fromScratch();
    }
    lerp( v, alpha ) {
        _v4In( this, v );
        v4Lerp( alpha );
        return this._fromScratch();
    }
    lerpVectors( v1, v2, alpha ) {
        _v4In( v1, v2 );
        v4Lerp( alpha );
        return this._fromScratch();
    }
    equals( v ) {
        return ( ( v.x === this.x ) && ( v.y === this.y ) && ( v.z === this.z ) && ( v.w === this.w ) );
    }
    fromArray( array, offset = 0 ) {
        this.x = array[ offset ];
        this.y = array[ offset + 1 ];
        this.z = array[ offset + 2 ];
        this.w = array[ offset + 3 ];
        return this;
    }
    toArray( array = [], offset = 0 ) {
        array[ offset ] = this.x;
        array[ offset + 1 ] = this.y;
        array[ offset + 2 ] = this.z;
        array[ offset + 3 ] = this.w;
        return array;
    }
    fromBufferAttribute( attribute, index ) {
        this.x = attribute.getX( index );
        this.y = attribute.getY( index );
        this.z = attribute.getZ( index );
        this.w = attribute.getW( index );
        return this;
    }
    random() {
        this.x = _jsRandom();
        this.y = _jsRandom();
        this.z = _jsRandom();
        this.w = _jsRandom();
        return this;
    }
    *[ Symbol.iterator ]() {
        yield this.x;
        yield this.y;
        yield this.z;
        yield this.w;
    }
    /// x, y, z and w from scratch slots 0..4, where the kernels leave their result.
    _fromScratch() {
        const s = _shimScratch();
        this.x = s[ 0 ];
        this.y = s[ 1 ];
        this.z = s[ 2 ];
        this.w = s[ 3 ];
        return this;
    }
    /// The wasm `WebVector4` — for the bindings that take one.
    _w() { return new WebVector4(this.x, this.y, this.z, this.w); }
}

// ---- Euler, Quaternion, Matrix3, Matrix4: three.js r165, computed in Rust ----
// src/three_shim/math holds the maths and src/wasm/shim_math.rs binds it;
// fields stay plain JS, copied through the scratch buffer.
/// Euler orders, numbered as `EulerOrder::from_index` takes them.
const _EULER_ORDERS = [ 'XYZ', 'YXZ', 'ZXY', 'ZYX', 'YZX', 'XZY' ];
const _M3_IDENTITY = [ 1, 0, 0, 0, 1, 0, 0, 0, 1 ];
const _M4_IDENTITY = [ 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1 ];
/// The upper 3×3 of a Matrix4's elements.
const _M4_ROTATION = [ 0, 1, 2, 4, 5, 6, 8, 9, 10 ];
/// Scratch slots 0..n into `e`, a matrix's elements.
function _elementsTake( s, e, n ) {
    for ( let i = 0; i < n; i ++ ) e[ i ] = s[ i ];
}
/// Flat quaternions `src0[off0..]` and `src1[off1..]` into slots 0..3 and 4..7.
function _flatPut( s, src0, off0, src1, off1 ) {
    for ( let i = 0; i < 4; i ++ ) {
        s[ i ] = src0[ off0 + i ];
        s[ 4 + i ] = src1[ off1 + i ];
    }
}
/// Slots 0..3 into `dst[off..]`.
function _flatTake( s, dst, off ) {
    for ( let i = 0; i < 4; i ++ ) dst[ off + i ] = s[ i ];
}

/// three.js r165 `Euler`: angles in `order`, kept in step with the owning
/// object's quaternion through `_onChange` (as three.js's Object3D does).
export class Euler {
    constructor( x = 0, y = 0, z = 0, order = Euler.DEFAULT_ORDER ) {
        this.isEuler = true;
        this._x = x;
        this._y = y;
        this._z = z;
        this._order = order;
    }
    get x() {
        return this._x;
    }
    set x( value ) {
        this._x = value;
        this._onChangeCallback();
    }
    get y() {
        return this._y;
    }
    set y( value ) {
        this._y = value;
        this._onChangeCallback();
    }
    get z() {
        return this._z;
    }
    set z( value ) {
        this._z = value;
        this._onChangeCallback();
    }
    get order() {
        return this._order;
    }
    set order( value ) {
        this._order = value;
        this._onChangeCallback();
    }
    set( x, y, z, order = this._order ) {
        this._x = x;
        this._y = y;
        this._z = z;
        this._order = order;
        this._onChangeCallback();
        return this;
    }
    clone() {
        return new this.constructor( this._x, this._y, this._z, this._order );
    }
    copy( euler ) {
        // A plain {x, y, z} keeps this order.
        this._x = euler._x ?? euler.x;
        this._y = euler._y ?? euler.y;
        this._z = euler._z ?? euler.z;
        this._order = euler._order ?? euler.order ?? this._order;
        this._onChangeCallback();
        return this;
    }
    setFromRotationMatrix( m, order = this._order, update = true ) {
        // assumes the upper 3x3 of m is a pure rotation matrix (i.e, unscaled)
        const o = _EULER_ORDERS.indexOf( order );
        if ( o < 0 ) {
            console.warn( 'THREE.Euler: .setFromRotationMatrix() encountered an unknown order: ' + order );
        } else {
            const s = _shimScratch();
            _elementsPut( s, 0, m.elements, 16 );
            eulerSetFromRotationMatrix( o );
            this._x = s[ 0 ];
            this._y = s[ 1 ];
            this._z = s[ 2 ];
        }
        this._order = order;
        if ( update === true ) this._onChangeCallback();
        return this;
    }
    setFromQuaternion( q, order = this._order, update = true ) {
        const o = _EULER_ORDERS.indexOf( order );
        if ( o < 0 ) return this.setFromRotationMatrix( _eulerMatrix.makeRotationFromQuaternion( q ), order, update );
        const s = _shimScratch();
        _v4Put( s, 0, q );
        eulerSetFromQuaternion( o );
        this._x = s[ 0 ];
        this._y = s[ 1 ];
        this._z = s[ 2 ];
        this._order = order;
        if ( update === true ) this._onChangeCallback();
        return this;
    }
    setFromVector3( v, order = this._order ) {
        return this.set( v.x, v.y, v.z, order );
    }
    reorder( newOrder ) {
        // WARNING: this discards revolution information -bhouston
        _eulerQuaternion.setFromEuler( this );
        return this.setFromQuaternion( _eulerQuaternion, newOrder );
    }
    equals( euler ) {
        return ( euler._x === this._x ) && ( euler._y === this._y ) && ( euler._z === this._z ) && ( euler._order === this._order );
    }
    fromArray( array ) {
        this._x = array[ 0 ];
        this._y = array[ 1 ];
        this._z = array[ 2 ];
        if ( array[ 3 ] !== undefined ) this._order = array[ 3 ];
        this._onChangeCallback();
        return this;
    }
    toArray( array = [], offset = 0 ) {
        array[ offset ] = this._x;
        array[ offset + 1 ] = this._y;
        array[ offset + 2 ] = this._z;
        array[ offset + 3 ] = this._order;
        return array;
    }
    _onChange( callback ) {
        this._onChangeCallback = callback;
        return this;
    }
    _onChangeCallback() {}
    *[ Symbol.iterator ]() {
        yield this._x;
        yield this._y;
        yield this._z;
        yield this._order;
    }
}
Euler.DEFAULT_ORDER = 'XYZ';

/// three.js r165 `Quaternion`, with `_onChange` notification.
export class Quaternion {
    constructor( x = 0, y = 0, z = 0, w = 1 ) {
        this.isQuaternion = true;
        this._x = x;
        this._y = y;
        this._z = z;
        this._w = w;
    }
    static slerpFlat( dst, dstOffset, src0, srcOffset0, src1, srcOffset1, t ) {
        // fuzz-free, array-based Quaternion SLERP operation
        const s = _shimScratch();
        _flatPut( s, src0, srcOffset0, src1, srcOffset1 );
        quatSlerpFlat( t );
        _flatTake( s, dst, dstOffset );
    }
    static multiplyQuaternionsFlat( dst, dstOffset, src0, srcOffset0, src1, srcOffset1 ) {
        const s = _shimScratch();
        _flatPut( s, src0, srcOffset0, src1, srcOffset1 );
        quatMultiply();
        _flatTake( s, dst, dstOffset );
        return dst;
    }
    get x() {
        return this._x;
    }
    set x( value ) {
        this._x = value;
        this._onChangeCallback();
    }
    get y() {
        return this._y;
    }
    set y( value ) {
        this._y = value;
        this._onChangeCallback();
    }
    get z() {
        return this._z;
    }
    set z( value ) {
        this._z = value;
        this._onChangeCallback();
    }
    get w() {
        return this._w;
    }
    set w( value ) {
        this._w = value;
        this._onChangeCallback();
    }
    set( x, y, z, w ) {
        this._x = x;
        this._y = y;
        this._z = z;
        this._w = w;
        this._onChangeCallback();
        return this;
    }
    clone() {
        return new this.constructor( this._x, this._y, this._z, this._w );
    }
    copy( quaternion ) {
        this._x = quaternion.x;
        this._y = quaternion.y;
        this._z = quaternion.z;
        this._w = quaternion.w;
        this._onChangeCallback();
        return this;
    }
    setFromEuler( euler, update = true ) {
        // A plain {x, y, z} reads as an XYZ Euler.
        const order = euler._order ?? euler.order ?? 'XYZ';
        const o = _EULER_ORDERS.indexOf( order );
        if ( o < 0 ) {
            console.warn( 'THREE.Quaternion: .setFromEuler() encountered an unknown order: ' + order );
        } else {
            const s = _shimScratch();
            _v3Put( s, 0, euler );
            quatSetFromEuler( o );
            this._take( s );
        }
        if ( update === true ) this._onChangeCallback();
        return this;
    }
    setFromAxisAngle( axis, angle ) {
        // assumes axis is normalized
        _v3Put( _shimScratch(), 0, axis );
        quatSetFromAxisAngle( angle );
        return this._fromScratch();
    }
    setFromRotationMatrix( m ) {
        // assumes the upper 3x3 of m is a pure rotation matrix (i.e, unscaled)
        _elementsPut( _shimScratch(), 0, m.elements, 16 );
        quatSetFromRotationMatrix();
        return this._fromScratch();
    }
    setFromUnitVectors( vFrom, vTo ) {
        // assumes direction vectors vFrom and vTo are normalized
        const s = _shimScratch();
        _v3Put( s, 0, vFrom );
        _v3Put( s, 3, vTo );
        quatSetFromUnitVectors();
        return this._fromScratch();
    }
    angleTo( q ) {
        this._put( q );
        return quatAngleTo();
    }
    rotateTowards( q, step ) {
        this._put( q );
        quatRotateTowards( step );
        return this._fromScratch();
    }
    identity() {
        return this.set( 0, 0, 0, 1 );
    }
    invert() {
        // quaternion is assumed to have unit length
        return this.conjugate();
    }
    conjugate() {
        this._put();
        quatConjugate();
        return this._fromScratch();
    }
    // The Vector4 kernels: a quaternion is laid out as one.
    dot( v ) {
        this._put( v );
        return _qDot();
    }
    lengthSq() {
        this._put();
        return _qLengthSq();
    }
    length() {
        this._put();
        return _qLength();
    }
    normalize() {
        this._put();
        quatNormalize();
        return this._fromScratch();
    }
    multiply( q ) {
        return this.multiplyQuaternions( this, q );
    }
    premultiply( q ) {
        return this.multiplyQuaternions( q, this );
    }
    multiplyQuaternions( a, b ) {
        const s = _shimScratch();
        _v4Put( s, 0, a );
        _v4Put( s, 4, b );
        quatMultiply();
        return this._fromScratch();
    }
    slerp( qb, t ) {
        if ( t === 0 ) return this;
        this._put( qb );
        quatSlerp( t );
        return this._fromScratch();
    }
    slerpQuaternions( qa, qb, t ) {
        return this.copy( qa ).slerp( qb, t );
    }
    random() {
        // sets this quaternion to a uniform random unit quaternnion
        quatRandom( _jsRandom(), _jsRandom(), _jsRandom() );
        return this._fromScratch();
    }
    equals( quaternion ) {
        return ( quaternion._x === this._x ) && ( quaternion._y === this._y ) && ( quaternion._z === this._z ) && ( quaternion._w === this._w );
    }
    fromArray( array, offset = 0 ) {
        this._x = array[ offset ];
        this._y = array[ offset + 1 ];
        this._z = array[ offset + 2 ];
        this._w = array[ offset + 3 ];
        this._onChangeCallback();
        return this;
    }
    toArray( array = [], offset = 0 ) {
        array[ offset ] = this._x;
        array[ offset + 1 ] = this._y;
        array[ offset + 2 ] = this._z;
        array[ offset + 3 ] = this._w;
        return array;
    }
    fromBufferAttribute( attribute, index ) {
        this._x = attribute.getX( index );
        this._y = attribute.getY( index );
        this._z = attribute.getZ( index );
        this._w = attribute.getW( index );
        this._onChangeCallback();
        return this;
    }
    toJSON() {
        return this.toArray();
    }
    /// This quaternion into scratch slots 0..3, and `q` (if given) into 4..7.
    _put( q ) {
        const s = _shimScratch();
        _v4Put( s, 0, this );
        if ( q !== undefined ) _v4Put( s, 4, q );
    }
    /// Slots 0..3 into the fields, without notifying.
    _take( s ) {
        this._x = s[ 0 ];
        this._y = s[ 1 ];
        this._z = s[ 2 ];
        this._w = s[ 3 ];
    }
    /// A kernel's result in slots 0..3 into the fields, then `_onChange`: the
    /// owner's callback runs kernels too, so it must come after every read.
    _fromScratch() {
        this._take( _shimScratch() );
        this._onChangeCallback();
        return this;
    }
    _onChange( callback ) {
        this._onChangeCallback = callback;
        return this;
    }
    _onChangeCallback() {}
    *[ Symbol.iterator ]() {
        yield this._x;
        yield this._y;
        yield this._z;
        yield this._w;
    }
}

export class Matrix3 {
    constructor( n11, n12, n13, n21, n22, n23, n31, n32, n33 ) {
        Matrix3.prototype.isMatrix3 = true;
        this.elements = _M3_IDENTITY.slice();
        if ( n11 !== undefined ) {
            this.set( n11, n12, n13, n21, n22, n23, n31, n32, n33 );
        }
    }
    set( n11, n12, n13, n21, n22, n23, n31, n32, n33 ) {
        const te = this.elements;
        te[ 0 ] = n11; te[ 1 ] = n21; te[ 2 ] = n31;
        te[ 3 ] = n12; te[ 4 ] = n22; te[ 5 ] = n32;
        te[ 6 ] = n13; te[ 7 ] = n23; te[ 8 ] = n33;
        return this;
    }
    identity() {
        this.set(
            1, 0, 0,
            0, 1, 0,
            0, 0, 1
        );
        return this;
    }
    copy( m ) {
        const te = this.elements;
        const me = m.elements;
        te[ 0 ] = me[ 0 ]; te[ 1 ] = me[ 1 ]; te[ 2 ] = me[ 2 ];
        te[ 3 ] = me[ 3 ]; te[ 4 ] = me[ 4 ]; te[ 5 ] = me[ 5 ];
        te[ 6 ] = me[ 6 ]; te[ 7 ] = me[ 7 ]; te[ 8 ] = me[ 8 ];
        return this;
    }
    extractBasis( xAxis, yAxis, zAxis ) {
        xAxis.setFromMatrix3Column( this, 0 );
        yAxis.setFromMatrix3Column( this, 1 );
        zAxis.setFromMatrix3Column( this, 2 );
        return this;
    }
    setFromMatrix4( m ) {
        const me = m.elements;
        this.set(
            me[ 0 ], me[ 4 ], me[ 8 ],
            me[ 1 ], me[ 5 ], me[ 9 ],
            me[ 2 ], me[ 6 ], me[ 10 ]
        );
        return this;
    }
    multiply( m ) {
        return this.multiplyMatrices( this, m );
    }
    premultiply( m ) {
        return this.multiplyMatrices( m, this );
    }
    multiplyMatrices( a, b ) {
        const s = _shimScratch();
        _elementsPut( s, 0, a.elements, 9 );
        _elementsPut( s, 9, b.elements, 9 );
        m3Multiply();
        return this._fromScratch();
    }
    multiplyScalar( s ) {
        this._put();
        m3MultiplyScalar( s );
        return this._fromScratch();
    }
    determinant() {
        this._put();
        return m3Determinant();
    }
    invert() {
        this._put();
        m3Invert();
        return this._fromScratch();
    }
    transpose() {
        let tmp;
        const m = this.elements;
        tmp = m[ 1 ]; m[ 1 ] = m[ 3 ]; m[ 3 ] = tmp;
        tmp = m[ 2 ]; m[ 2 ] = m[ 6 ]; m[ 6 ] = tmp;
        tmp = m[ 5 ]; m[ 5 ] = m[ 7 ]; m[ 7 ] = tmp;
        return this;
    }
    getNormalMatrix( matrix4 ) {
        _elementsPut( _shimScratch(), 0, matrix4.elements, 16 );
        m3GetNormalMatrix();
        return this._fromScratch();
    }
    transposeIntoArray( r ) {
        const m = this.elements;
        r[ 0 ] = m[ 0 ];
        r[ 1 ] = m[ 3 ];
        r[ 2 ] = m[ 6 ];
        r[ 3 ] = m[ 1 ];
        r[ 4 ] = m[ 4 ];
        r[ 5 ] = m[ 7 ];
        r[ 6 ] = m[ 2 ];
        r[ 7 ] = m[ 5 ];
        r[ 8 ] = m[ 8 ];
        return this;
    }
    setUvTransform( tx, ty, sx, sy, rotation, cx, cy ) {
        m3SetUvTransform( tx, ty, sx, sy, rotation, cx, cy );
        return this._fromScratch();
    }
    //
    scale( sx, sy ) {
        this._put();
        m3Scale( sx, sy );
        return this._fromScratch();
    }
    rotate( theta ) {
        this._put();
        m3Rotate( theta );
        return this._fromScratch();
    }
    translate( tx, ty ) {
        this._put();
        m3Translate( tx, ty );
        return this._fromScratch();
    }
    // for 2D Transforms
    makeTranslation( x, y ) {
        if ( x.isVector2 ) {
            this.set(
                1, 0, x.x,
                0, 1, x.y,
                0, 0, 1
            );
        } else {
            this.set(
                1, 0, x,
                0, 1, y,
                0, 0, 1
            );
        }
        return this;
    }
    makeRotation( theta ) {
        // counterclockwise
        m3MakeRotation( theta );
        return this._fromScratch();
    }
    makeScale( x, y ) {
        this.set(
            x, 0, 0,
            0, y, 0,
            0, 0, 1
        );
        return this;
    }
    //
    equals( matrix ) {
        const s = _shimScratch();
        _elementsPut( s, 0, this.elements, 9 );
        _elementsPut( s, 9, matrix.elements, 9 );
        return m3Equals();
    }
    fromArray( array, offset = 0 ) {
        for ( let i = 0; i < 9; i ++ ) {
            this.elements[ i ] = array[ i + offset ];
        }
        return this;
    }
    toArray( array = [], offset = 0 ) {
        const te = this.elements;
        array[ offset ] = te[ 0 ];
        array[ offset + 1 ] = te[ 1 ];
        array[ offset + 2 ] = te[ 2 ];
        array[ offset + 3 ] = te[ 3 ];
        array[ offset + 4 ] = te[ 4 ];
        array[ offset + 5 ] = te[ 5 ];
        array[ offset + 6 ] = te[ 6 ];
        array[ offset + 7 ] = te[ 7 ];
        array[ offset + 8 ] = te[ 8 ];
        return array;
    }
    clone() {
        return new this.constructor().fromArray( this.elements );
    }
    /// The elements into scratch slots 0..8.
    _put() {
        _elementsPut( _shimScratch(), 0, this.elements, 9 );
    }
    /// A kernel's result in slots 0..8 into the elements.
    _fromScratch() {
        _elementsTake( _shimScratch(), this.elements, 9 );
        return this;
    }
}

export class Matrix4 {
    constructor() {
        this.elements = _M4_IDENTITY.slice();
    }
    set(n11, n12, n13, n14, n21, n22, n23, n24, n31, n32, n33, n34, n41, n42, n43, n44) {
        const e = this.elements;
        e[0]=n11; e[4]=n12; e[8]=n13; e[12]=n14;
        e[1]=n21; e[5]=n22; e[9]=n23; e[13]=n24;
        e[2]=n31; e[6]=n32; e[10]=n33; e[14]=n34;
        e[3]=n41; e[7]=n42; e[11]=n43; e[15]=n44;
        return this;
    }
    identity() { return this.set(1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1); }
    setPosition(x, y, z) {
        if (typeof x === 'object') { y = x.y; z = x.z; x = x.x; }
        this.elements[12] = x; this.elements[13] = y; this.elements[14] = z;
        return this;
    }
    copy(m) { for (let i = 0; i < 16; i++) this.elements[i] = m.elements[i]; return this; }
    clone() { return new Matrix4().fromArray(this.elements); }
    fromArray(a, off = 0) { for (let i = 0; i < 16; i++) this.elements[i] = a[off + i]; return this; }
    toArray(a = [], off = 0) { for (let i = 0; i < 16; i++) a[off + i] = this.elements[i]; return a; }
    makeTranslation(x, y, z) {
        if (typeof x === 'object') { y = x.y; z = x.z; x = x.x; }
        return this.set(1,0,0,x, 0,1,0,y, 0,0,1,z, 0,0,0,1);
    }
    makeScale(x, y, z) { return this.set(x,0,0,0, 0,y,0,0, 0,0,z,0, 0,0,0,1); }
    makeRotationX(t) { m4MakeRotationX(t); return this._fromScratch(); }
    makeRotationY(t) { m4MakeRotationY(t); return this._fromScratch(); }
    makeRotationZ(t) { m4MakeRotationZ(t); return this._fromScratch(); }
    makeRotationAxis(axis, angle) {
        // Based on http://www.gamedev.net/reference/articles/article1199.asp
        _v3Put(_shimScratch(), 0, axis);
        m4MakeRotationAxis(angle);
        return this._fromScratch();
    }
    makeRotationFromQuaternion(q) {
        _v4Put(_shimScratch(), 0, q);
        m4MakeRotationFromQuaternion();
        return this._fromScratch();
    }
    makePerspective(fovDeg_or_left, aspect_or_right, near_or_top, far_or_bottom, near_, far_) {
        // Support both signatures: (fov, aspect, near, far) and (left, right, top, bottom, near, far).
        if (arguments.length === 4) m4MakePerspectiveFov(fovDeg_or_left, aspect_or_right, near_or_top, far_or_bottom);
        else m4MakePerspective(fovDeg_or_left, aspect_or_right, near_or_top, far_or_bottom, near_, far_);
        return this._fromScratch();
    }
    makeOrthographic(l, r, t, b, n, f) {
        m4MakeOrthographic(l, r, t, b, n, f);
        return this._fromScratch();
    }
    multiply(m) { return this.multiplyMatrices(this, m); }
    premultiply(m) { return this.multiplyMatrices(m, this); }
    multiplyMatrices(a, b) {
        const s = _shimScratch();
        _elementsPut(s, 0, a.elements, 16);
        _elementsPut(s, 16, b.elements, 16);
        m4Multiply();
        return this._fromScratch();
    }
    transpose() {
        const e = this.elements; let t;
        t = e[1]; e[1] = e[4]; e[4] = t;
        t = e[2]; e[2] = e[8]; e[8] = t;
        t = e[6]; e[6] = e[9]; e[9] = t;
        t = e[3]; e[3] = e[12]; e[12] = t;
        t = e[7]; e[7] = e[13]; e[13] = t;
        t = e[11]; e[11] = e[14]; e[14] = t;
        return this;
    }
    invert() {
        // based on http://www.euclideanspace.com/maths/algebra/matrix/functions/inverse/fourD/index.htm
        // The zero matrix when singular, as three.js.
        this._put();
        m4Invert();
        return this._fromScratch();
    }
    compose(pos, quat, scl) {
        const s = _shimScratch();
        _v3Put(s, 0, pos);
        _v4Put(s, 3, quat);
        _v3Put(s, 7, scl);
        m4Compose();
        return this._fromScratch();
    }
    determinant() {
        this._put();
        return m4Determinant();
    }
    multiplyScalar( s ) {
        this._put();
        m4MultiplyScalar( s );
        return this._fromScratch();
    }
    // ---- three.js r165 ----
    extractBasis( xAxis, yAxis, zAxis ) {
        xAxis.setFromMatrixColumn( this, 0 );
        yAxis.setFromMatrixColumn( this, 1 );
        zAxis.setFromMatrixColumn( this, 2 );
        return this;
    }
    makeBasis( xAxis, yAxis, zAxis ) {
        this.set(
            xAxis.x, yAxis.x, zAxis.x, 0,
            xAxis.y, yAxis.y, zAxis.y, 0,
            xAxis.z, yAxis.z, zAxis.z, 0,
            0, 0, 0, 1
        );
        return this;
    }
    extractRotation( m ) {
        // this method does not support reflection matrices
        _elementsPut( _shimScratch(), 0, m.elements, 16 );
        m4ExtractRotation();
        return this._fromScratch();
    }
    makeRotationFromEuler( euler ) {
        // An unknown order reads as XYZ.
        _v3Put( _shimScratch(), 0, euler );
        m4MakeRotationFromEuler( _EULER_ORDERS.indexOf( euler.order ) );
        return this._fromScratch();
    }
    lookAt( eye, target, up ) {
        const s = _shimScratch(), te = this.elements;
        _v3Put( s, 0, eye );
        _v3Put( s, 3, target );
        _v3Put( s, 6, up );
        m4LookAt();
        // the rotation part only, as three.js
        for ( const i of _M4_ROTATION ) te[ i ] = s[ i ];
        return this;
    }
    scale( v ) {
        const s = _shimScratch();
        _elementsPut( s, 0, this.elements, 16 );
        _v3Put( s, 16, v );
        m4Scale();
        return this._fromScratch();
    }
    getMaxScaleOnAxis() {
        this._put();
        return m4GetMaxScaleOnAxis();
    }
    makeShear( xy, xz, yx, yz, zx, zy ) {
        this.set(
            1, yx, zx, 0,
            xy, 1, zy, 0,
            xz, yz, 1, 0,
            0, 0, 0, 1
        );
        return this;
    }
    decompose( position, quaternion, scale ) {
        const s = _shimScratch();
        this._put();
        m4Decompose();
        // Read every slot before writing any: `position` and `quaternion` are
        // an object's, and their change callbacks run kernels of their own.
        const px = s[ 0 ], py = s[ 1 ], pz = s[ 2 ];
        const qx = s[ 3 ], qy = s[ 4 ], qz = s[ 5 ], qw = s[ 6 ];
        const sx = s[ 7 ], sy = s[ 8 ], sz = s[ 9 ];
        position.x = px;
        position.y = py;
        position.z = pz;
        quaternion.set( qx, qy, qz, qw );
        scale.x = sx;
        scale.y = sy;
        scale.z = sz;
        return this;
    }
    equals( matrix ) {
        const s = _shimScratch();
        _elementsPut( s, 0, this.elements, 16 );
        _elementsPut( s, 16, matrix.elements, 16 );
        return m4Equals();
    }
    copyPosition( m ) {
        const te = this.elements, me = m.elements;
        te[ 12 ] = me[ 12 ];
        te[ 13 ] = me[ 13 ];
        te[ 14 ] = me[ 14 ];
        return this;
    }
    setFromMatrix3( m ) {
        const me = m.elements;
        this.set(
            me[ 0 ], me[ 3 ], me[ 6 ], 0,
            me[ 1 ], me[ 4 ], me[ 7 ], 0,
            me[ 2 ], me[ 5 ], me[ 8 ], 0,
            0, 0, 0, 1
        );
        return this;
    }
    /// The elements into scratch slots 0..15.
    _put() {
        _elementsPut( _shimScratch(), 0, this.elements, 16 );
    }
    /// A kernel's result in slots 0..15 into the elements.
    _fromScratch() {
        _elementsTake( _shimScratch(), this.elements, 16 );
        return this;
    }
}
// Scratch values for Euler (three.js keeps the same module-level ones).
const _eulerMatrix = new Matrix4();
const _eulerQuaternion = new Quaternion();
// three.js's type flags, which three.js code (and addons) test.
Vector2.prototype.isVector2 = true;
Vector3.prototype.isVector3 = true;
Vector4.prototype.isVector4 = true;
Matrix3.prototype.isMatrix3 = true;
Matrix4.prototype.isMatrix4 = true;
Color.prototype.isColor = true;

// ---- Box2 … Line3, OBB: three.js r165, computed in Rust ----
// src/three_shim/bounds.rs holds the maths; src/wasm/shim_bounds.rs binds it.
// The values stay plain fields here. A kernel reads its receiver from scratch
// slot 0 and its arguments packed after it, each at its natural width; a
// changed receiver comes back at slot 0 and any other result at `_B_OUT`.
const _B_OUT = 128;
function _bV2( s, i, v ) {
    s[ i ] = v.x;
    s[ i + 1 ] = v.y;
}
function _bV3( s, i, v ) {
    s[ i ] = v.x;
    s[ i + 1 ] = v.y;
    s[ i + 2 ] = v.z;
}
/// A Vector2/3/4 at four slots, zero-padded.
function _bV4( s, i, v ) {
    s[ i ] = v.x;
    s[ i + 1 ] = v.y;
    s[ i + 2 ] = v.z ?? 0;
    s[ i + 3 ] = v.w ?? 0;
}
function _bBox2( s, i, b ) {
    s[ i ] = b.min.x;
    s[ i + 1 ] = b.min.y;
    s[ i + 2 ] = b.max.x;
    s[ i + 3 ] = b.max.y;
}
function _bBox3( s, i, b ) {
    s[ i ] = b.min.x;
    s[ i + 1 ] = b.min.y;
    s[ i + 2 ] = b.min.z;
    s[ i + 3 ] = b.max.x;
    s[ i + 4 ] = b.max.y;
    s[ i + 5 ] = b.max.z;
}
/// A Sphere's or Plane's vector and number.
function _bV3N( s, i, v, n ) {
    s[ i ] = v.x;
    s[ i + 1 ] = v.y;
    s[ i + 2 ] = v.z;
    s[ i + 3 ] = n;
}
/// A Ray's or Line3's two vectors.
function _bV3V3( s, i, a, b ) {
    s[ i ] = a.x;
    s[ i + 1 ] = a.y;
    s[ i + 2 ] = a.z;
    s[ i + 3 ] = b.x;
    s[ i + 4 ] = b.y;
    s[ i + 5 ] = b.z;
}
function _bTri( s, i, a, b, c ) {
    s[ i ] = a.x;
    s[ i + 1 ] = a.y;
    s[ i + 2 ] = a.z;
    s[ i + 3 ] = b.x;
    s[ i + 4 ] = b.y;
    s[ i + 5 ] = b.z;
    s[ i + 6 ] = c.x;
    s[ i + 7 ] = c.y;
    s[ i + 8 ] = c.z;
}
/// A Matrix3's or Matrix4's `elements`.
function _bMat( s, i, m ) {
    const e = m.elements;
    for ( let k = 0; k < e.length; k ++ ) s[ i + k ] = e[ k ];
}
function _bObb( s, i, o ) {
    s[ i ] = o.center.x;
    s[ i + 1 ] = o.center.y;
    s[ i + 2 ] = o.center.z;
    s[ i + 3 ] = o.halfSize.x;
    s[ i + 4 ] = o.halfSize.y;
    s[ i + 5 ] = o.halfSize.z;
    const e = o.rotation.elements;
    for ( let k = 0; k < 9; k ++ ) s[ i + 6 + k ] = e[ k ];
}
function _bFrustum( s, i, f ) {
    for ( let k = 0; k < 6; k ++ ) {
        const p = f.planes[ k ];
        s[ i + 4 * k ] = p.normal.x;
        s[ i + 4 * k + 1 ] = p.normal.y;
        s[ i + 4 * k + 2 ] = p.normal.z;
        s[ i + 4 * k + 3 ] = p.constant;
    }
}
/// `[x0, y0, x1, …]` of Vector2s.
function _bPoints2( points ) {
    const a = new Float64Array( points.length * 2 );
    for ( let k = 0; k < points.length; k ++ ) {
        a[ k * 2 ] = points[ k ].x;
        a[ k * 2 + 1 ] = points[ k ].y;
    }
    return a;
}
/// `[x0, y0, z0, x1, …]` of Vector3s.
function _bPoints3( points ) {
    const a = new Float64Array( points.length * 3 );
    for ( let k = 0; k < points.length; k ++ ) {
        a[ k * 3 ] = points[ k ].x;
        a[ k * 3 + 1 ] = points[ k ].y;
        a[ k * 3 + 2 ] = points[ k ].z;
    }
    return a;
}
function _bGetV2( s, i, t ) {
    return t.set( s[ i ], s[ i + 1 ] );
}
function _bGetV3( s, i, t ) {
    return t.set( s[ i ], s[ i + 1 ], s[ i + 2 ] );
}
function _bGetBox2( s, i, b ) {
    b.min.set( s[ i ], s[ i + 1 ] );
    b.max.set( s[ i + 2 ], s[ i + 3 ] );
    return b;
}
function _bGetBox3( s, i, b ) {
    b.min.set( s[ i ], s[ i + 1 ], s[ i + 2 ] );
    b.max.set( s[ i + 3 ], s[ i + 4 ], s[ i + 5 ] );
    return b;
}
function _bGetSphere( s, i, sphere ) {
    sphere.center.set( s[ i ], s[ i + 1 ], s[ i + 2 ] );
    sphere.radius = s[ i + 3 ];
    return sphere;
}
function _bGetPlane( s, i, plane ) {
    plane.normal.set( s[ i ], s[ i + 1 ], s[ i + 2 ] );
    plane.constant = s[ i + 3 ];
    return plane;
}
function _bGetObb( s, i, o ) {
    o.center.set( s[ i ], s[ i + 1 ], s[ i + 2 ] );
    o.halfSize.set( s[ i + 3 ], s[ i + 4 ], s[ i + 5 ] );
    const e = o.rotation.elements;
    for ( let k = 0; k < 9; k ++ ) e[ k ] = s[ i + 6 + k ];
    return o;
}
function _bGetFrustum( s, i, f ) {
    for ( let k = 0; k < 6; k ++ ) {
        const p = f.planes[ k ];
        p.normal.x = s[ i + 4 * k ];
        p.normal.y = s[ i + 4 * k + 1 ];
        p.normal.z = s[ i + 4 * k + 2 ];
        p.constant = s[ i + 4 * k + 3 ];
    }
    return f;
}

export class Box2 {
    constructor( min = new Vector2( + Infinity, + Infinity ), max = new Vector2( - Infinity, - Infinity ) ) {
        this.isBox2 = true;
        this.min = min;
        this.max = max;
    }
    set( min, max ) {
        this.min.copy( min );
        this.max.copy( max );
        return this;
    }
    setFromPoints( points ) {
        shimBox2SetFromPoints( _bPoints2( points ) );
        return _bGetBox2( _shimScratch(), 0, this );
    }
    setFromCenterAndSize( center, size ) {
        const s = _shimScratch();
        _bV2( s, 0, center );
        _bV2( s, 2, size );
        shimBox2SetFromCenterAndSize();
        return _bGetBox2( s, 0, this );
    }
    clone() {
        return new this.constructor().copy( this );
    }
    copy( box ) {
        this.min.copy( box.min );
        this.max.copy( box.max );
        return this;
    }
    makeEmpty() {
        this.min.x = this.min.y = + Infinity;
        this.max.x = this.max.y = - Infinity;
        return this;
    }
    isEmpty() {
        _bBox2( _shimScratch(), 0, this );
        return shimBox2IsEmpty();
    }
    getCenter( target ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        shimBox2GetCenter();
        return _bGetV2( s, _B_OUT, target );
    }
    getSize( target ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        shimBox2GetSize();
        return _bGetV2( s, _B_OUT, target );
    }
    expandByPoint( point ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bV2( s, 4, point );
        shimBox2ExpandByPoint();
        return _bGetBox2( s, 0, this );
    }
    expandByVector( vector ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bV2( s, 4, vector );
        shimBox2ExpandByVector();
        return _bGetBox2( s, 0, this );
    }
    expandByScalar( scalar ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        s[ 4 ] = scalar;
        shimBox2ExpandByScalar();
        return _bGetBox2( s, 0, this );
    }
    containsPoint( point ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bV2( s, 4, point );
        return shimBox2ContainsPoint();
    }
    containsBox( box ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bBox2( s, 4, box );
        return shimBox2ContainsBox();
    }
    getParameter( point, target ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bV2( s, 4, point );
        shimBox2GetParameter();
        return _bGetV2( s, _B_OUT, target );
    }
    intersectsBox( box ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bBox2( s, 4, box );
        return shimBox2IntersectsBox();
    }
    clampPoint( point, target ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bV2( s, 4, point );
        shimBox2ClampPoint();
        return _bGetV2( s, _B_OUT, target );
    }
    distanceToPoint( point ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bV2( s, 4, point );
        return shimBox2DistanceToPoint();
    }
    intersect( box ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bBox2( s, 4, box );
        shimBox2Intersect();
        return _bGetBox2( s, 0, this );
    }
    union( box ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bBox2( s, 4, box );
        shimBox2Union();
        return _bGetBox2( s, 0, this );
    }
    translate( offset ) {
        const s = _shimScratch();
        _bBox2( s, 0, this );
        _bV2( s, 4, offset );
        shimBox2Translate();
        return _bGetBox2( s, 0, this );
    }
    equals( box ) {
        return box.min.equals( this.min ) && box.max.equals( this.max );
    }
}
export class Box3 {
    constructor( min = new Vector3( + Infinity, + Infinity, + Infinity ), max = new Vector3( - Infinity, - Infinity, - Infinity ) ) {
        this.isBox3 = true;
        this.min = min;
        this.max = max;
    }
    set( min, max ) {
        this.min.copy( min );
        this.max.copy( max );
        return this;
    }
    setFromArray( array ) {
        shimBox3SetFromArray( array );
        return _bGetBox3( _shimScratch(), 0, this );
    }
    setFromBufferAttribute( attribute ) {
        const xyz = new Float64Array( attribute.count * 3 );
        for ( let i = 0, il = attribute.count; i < il; i ++ ) {
            xyz[ i * 3 ] = attribute.getX( i );
            xyz[ i * 3 + 1 ] = attribute.getY( i );
            xyz[ i * 3 + 2 ] = attribute.getZ( i );
        }
        return this.setFromArray( xyz );
    }
    setFromPoints( points ) {
        return this.setFromArray( _bPoints3( points ) );
    }
    setFromCenterAndSize( center, size ) {
        const s = _shimScratch();
        _bV3( s, 0, center );
        _bV3( s, 3, size );
        shimBox3SetFromCenterAndSize();
        return _bGetBox3( s, 0, this );
    }
    setFromObject( object, precise = false ) {
        this.makeEmpty();
        return this.expandByObject( object, precise );
    }
    clone() {
        return new this.constructor().copy( this );
    }
    copy( box ) {
        this.min.copy( box.min );
        this.max.copy( box.max );
        return this;
    }
    makeEmpty() {
        this.min.x = this.min.y = this.min.z = + Infinity;
        this.max.x = this.max.y = this.max.z = - Infinity;
        return this;
    }
    isEmpty() {
        _bBox3( _shimScratch(), 0, this );
        return shimBox3IsEmpty();
    }
    getCenter( target ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        shimBox3GetCenter();
        return _bGetV3( s, _B_OUT, target );
    }
    getSize( target ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        shimBox3GetSize();
        return _bGetV3( s, _B_OUT, target );
    }
    expandByPoint( point ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bV3( s, 6, point );
        shimBox3ExpandByPoint();
        return _bGetBox3( s, 0, this );
    }
    expandByVector( vector ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bV3( s, 6, vector );
        shimBox3ExpandByVector();
        return _bGetBox3( s, 0, this );
    }
    expandByScalar( scalar ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        s[ 6 ] = scalar;
        shimBox3ExpandByScalar();
        return _bGetBox3( s, 0, this );
    }
    expandByObject( object, precise = false ) {
        // three.js r165's walk over the object and its children, in the
        // order `traverse` visits them.
        const nodes = [];
        object.traverse( ( o ) => nodes.push( o ) );
        for ( const o of nodes ) this._expandByNode( o, precise ); // glue: marshal
        return this;
    }
    // One node of `expandByObject`. The bounds themselves are Rust's: the
    // geometry's box (`_geometryBoundingBox`), or each vertex of the mirrored
    // node — morphed and skinned as `getVertexPosition` poses it — placed by
    // this `matrixWorld`.
    _expandByNode( object, precise ) {
        object.updateWorldMatrix( false, false );
        const geometry = _boundsGeometryOf( object );
        if ( geometry !== undefined ) {
            if ( precise === true && object.isInstancedMesh !== true && _boundsHavePositions( geometry ) ) {
                const b = _objectVertexBounds( object, 0, object.matrixWorld );
                if ( b ) {
                    _box3_box.min.set( b[ 0 ], b[ 1 ], b[ 2 ] );
                    _box3_box.max.set( b[ 3 ], b[ 4 ], b[ 5 ] );
                    this.union( _box3_box );
                }
            } else {
                if ( object.boundingBox !== undefined ) {
                    // object-level bounding box
                    if ( object.boundingBox === null ) {
                        object.computeBoundingBox();
                    }
                    _box3_box.copy( object.boundingBox );
                } else {
                    // geometry-level bounding box
                    _box3_box.copy( _geometryBoundingBox( geometry ) );
                }
                // `_box3_box.applyMatrix4( matrixWorld )`, then `union` it.
                const s = _shimScratch();
                _bBox3( s, 0, this );
                _bBox3( s, 6, _box3_box );
                _bMat( s, 12, object.matrixWorld );
                shimBox3UnionTransformed();
                _bGetBox3( s, 0, this );
            }
        }
    }
    containsPoint( point ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bV3( s, 6, point );
        return shimBox3ContainsPoint();
    }
    containsBox( box ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bBox3( s, 6, box );
        return shimBox3ContainsBox();
    }
    getParameter( point, target ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bV3( s, 6, point );
        shimBox3GetParameter();
        return _bGetV3( s, _B_OUT, target );
    }
    intersectsBox( box ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bBox3( s, 6, box );
        return shimBox3IntersectsBox();
    }
    intersectsSphere( sphere ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bV3N( s, 6, sphere.center, sphere.radius );
        return shimBox3IntersectsSphere();
    }
    intersectsPlane( plane ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bV3N( s, 6, plane.normal, plane.constant );
        return shimBox3IntersectsPlane();
    }
    intersectsTriangle( triangle ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bTri( s, 6, triangle.a, triangle.b, triangle.c );
        return shimBox3IntersectsTriangle();
    }
    clampPoint( point, target ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bV3( s, 6, point );
        shimBox3ClampPoint();
        return _bGetV3( s, _B_OUT, target );
    }
    distanceToPoint( point ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bV3( s, 6, point );
        return shimBox3DistanceToPoint();
    }
    getBoundingSphere( target ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        shimBox3GetBoundingSphere();
        return _bGetSphere( s, _B_OUT, target );
    }
    intersect( box ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bBox3( s, 6, box );
        shimBox3Intersect();
        return _bGetBox3( s, 0, this );
    }
    union( box ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bBox3( s, 6, box );
        shimBox3Union();
        return _bGetBox3( s, 0, this );
    }
    applyMatrix4( matrix ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bMat( s, 6, matrix );
        shimBox3ApplyMatrix4();
        return _bGetBox3( s, 0, this );
    }
    translate( offset ) {
        const s = _shimScratch();
        _bBox3( s, 0, this );
        _bV3( s, 6, offset );
        shimBox3Translate();
        return _bGetBox3( s, 0, this );
    }
    equals( box ) {
        return box.min.equals( this.min ) && box.max.equals( this.max );
    }
}
export class Sphere {
    constructor( center = new Vector3(), radius = - 1 ) {
        this.isSphere = true;
        this.center = center;
        this.radius = radius;
    }
    set( center, radius ) {
        this.center.copy( center );
        this.radius = radius;
        return this;
    }
    setFromPoints( points, optionalCenter ) {
        const xyz = _bPoints3( points );
        if ( optionalCenter !== undefined ) _bV3( _shimScratch(), 0, optionalCenter );
        shimSphereSetFromPoints( xyz, optionalCenter !== undefined );
        return _bGetSphere( _shimScratch(), 0, this );
    }
    copy( sphere ) {
        this.center.copy( sphere.center );
        this.radius = sphere.radius;
        return this;
    }
    isEmpty() {
        _bV3N( _shimScratch(), 0, this.center, this.radius );
        return shimSphereIsEmpty();
    }
    makeEmpty() {
        this.center.set( 0, 0, 0 );
        this.radius = - 1;
        return this;
    }
    containsPoint( point ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.center, this.radius );
        _bV3( s, 4, point );
        return shimSphereContainsPoint();
    }
    distanceToPoint( point ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.center, this.radius );
        _bV3( s, 4, point );
        return shimSphereDistanceToPoint();
    }
    intersectsSphere( sphere ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.center, this.radius );
        _bV3N( s, 4, sphere.center, sphere.radius );
        return shimSphereIntersectsSphere();
    }
    intersectsBox( box ) {
        return box.intersectsSphere( this );
    }
    intersectsPlane( plane ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.center, this.radius );
        _bV3N( s, 4, plane.normal, plane.constant );
        return shimSphereIntersectsPlane();
    }
    clampPoint( point, target ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.center, this.radius );
        _bV3( s, 4, point );
        shimSphereClampPoint();
        return _bGetV3( s, _B_OUT, target );
    }
    getBoundingBox( target ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.center, this.radius );
        shimSphereGetBoundingBox();
        return _bGetBox3( s, _B_OUT, target );
    }
    applyMatrix4( matrix ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.center, this.radius );
        _bMat( s, 4, matrix );
        shimSphereApplyMatrix4();
        return _bGetSphere( s, 0, this );
    }
    translate( offset ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.center, this.radius );
        _bV3( s, 4, offset );
        shimSphereTranslate();
        return _bGetSphere( s, 0, this );
    }
    expandByPoint( point ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.center, this.radius );
        _bV3( s, 4, point );
        shimSphereExpandByPoint();
        return _bGetSphere( s, 0, this );
    }
    union( sphere ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.center, this.radius );
        _bV3N( s, 4, sphere.center, sphere.radius );
        shimSphereUnion();
        return _bGetSphere( s, 0, this );
    }
    equals( sphere ) {
        return sphere.center.equals( this.center ) && ( sphere.radius === this.radius );
    }
    clone() {
        return new this.constructor().copy( this );
    }
}
export class Ray {
    constructor( origin = new Vector3(), direction = new Vector3( 0, 0, - 1 ) ) {
        this.origin = origin;
        this.direction = direction;
    }
    set( origin, direction ) {
        this.origin.copy( origin );
        this.direction.copy( direction );
        return this;
    }
    copy( ray ) {
        this.origin.copy( ray.origin );
        this.direction.copy( ray.direction );
        return this;
    }
    at( t, target ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        s[ 6 ] = t;
        shimRayAt();
        return _bGetV3( s, _B_OUT, target );
    }
    lookAt( v ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bV3( s, 6, v );
        shimRayLookAt();
        _bGetV3( s, 3, this.direction );
        return this;
    }
    recast( t ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        s[ 6 ] = t;
        shimRayRecast();
        _bGetV3( s, 0, this.origin );
        return this;
    }
    closestPointToPoint( point, target ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bV3( s, 6, point );
        shimRayClosestPointToPoint();
        return _bGetV3( s, _B_OUT, target );
    }
    distanceToPoint( point ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bV3( s, 6, point );
        return shimRayDistanceToPoint();
    }
    distanceSqToPoint( point ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bV3( s, 6, point );
        return shimRayDistanceSqToPoint();
    }
    distanceSqToSegment( v0, v1, optionalPointOnRay, optionalPointOnSegment ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bV3V3( s, 6, v0, v1 );
        const sqrDist = shimRayDistanceSqToSegment();
        if ( optionalPointOnRay ) _bGetV3( s, _B_OUT, optionalPointOnRay );
        if ( optionalPointOnSegment ) optionalPointOnSegment.set( s[ _B_OUT + 3 ], s[ _B_OUT + 4 ], s[ _B_OUT + 5 ] );
        return sqrDist;
    }
    intersectSphere( sphere, target ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bV3N( s, 6, sphere.center, sphere.radius );
        return shimRayIntersectSphere() ? _bGetV3( s, _B_OUT, target ) : null;
    }
    intersectsSphere( sphere ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bV3N( s, 6, sphere.center, sphere.radius );
        return shimRayIntersectsSphere();
    }
    distanceToPlane( plane ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bV3N( s, 6, plane.normal, plane.constant );
        return shimRayDistanceToPlane() ?? null;
    }
    intersectPlane( plane, target ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bV3N( s, 6, plane.normal, plane.constant );
        return shimRayIntersectPlane() ? _bGetV3( s, _B_OUT, target ) : null;
    }
    intersectsPlane( plane ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bV3N( s, 6, plane.normal, plane.constant );
        return shimRayIntersectsPlane();
    }
    intersectBox( box, target ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bBox3( s, 6, box );
        return shimRayIntersectBox() ? _bGetV3( s, _B_OUT, target ) : null;
    }
    intersectsBox( box ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bBox3( s, 6, box );
        return shimRayIntersectsBox();
    }
    intersectTriangle( a, b, c, backfaceCulling, target ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bTri( s, 6, a, b, c );
        s[ 15 ] = backfaceCulling ? 1 : 0;
        return shimRayIntersectTriangle() ? _bGetV3( s, _B_OUT, target ) : null;
    }
    applyMatrix4( matrix4 ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.origin, this.direction );
        _bMat( s, 6, matrix4 );
        shimRayApplyMatrix4();
        _bGetV3( s, 0, this.origin );
        _bGetV3( s, 3, this.direction );
        return this;
    }
    equals( ray ) {
        return ray.origin.equals( this.origin ) && ray.direction.equals( this.direction );
    }
    clone() {
        return new this.constructor().copy( this );
    }
}
export class Plane {
    constructor( normal = new Vector3( 1, 0, 0 ), constant = 0 ) {
        this.isPlane = true;
        // normal is assumed to be normalized
        this.normal = normal;
        this.constant = constant;
    }
    set( normal, constant ) {
        this.normal.copy( normal );
        this.constant = constant;
        return this;
    }
    setComponents( x, y, z, w ) {
        this.normal.set( x, y, z );
        this.constant = w;
        return this;
    }
    setFromNormalAndCoplanarPoint( normal, point ) {
        const s = _shimScratch();
        _bV3V3( s, 0, normal, point );
        shimPlaneSetFromNormalAndCoplanarPoint();
        return _bGetPlane( s, 0, this );
    }
    setFromCoplanarPoints( a, b, c ) {
        const s = _shimScratch();
        _bTri( s, 0, a, b, c );
        shimPlaneSetFromCoplanarPoints();
        return _bGetPlane( s, 0, this );
    }
    copy( plane ) {
        this.normal.copy( plane.normal );
        this.constant = plane.constant;
        return this;
    }
    normalize() {
        const s = _shimScratch();
        _bV3N( s, 0, this.normal, this.constant );
        shimPlaneNormalize();
        return _bGetPlane( s, 0, this );
    }
    negate() {
        const s = _shimScratch();
        _bV3N( s, 0, this.normal, this.constant );
        shimPlaneNegate();
        return _bGetPlane( s, 0, this );
    }
    distanceToPoint( point ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.normal, this.constant );
        _bV3( s, 4, point );
        return shimPlaneDistanceToPoint();
    }
    distanceToSphere( sphere ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.normal, this.constant );
        _bV3N( s, 4, sphere.center, sphere.radius );
        return shimPlaneDistanceToSphere();
    }
    projectPoint( point, target ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.normal, this.constant );
        _bV3( s, 4, point );
        shimPlaneProjectPoint();
        return _bGetV3( s, _B_OUT, target );
    }
    intersectLine( line, target ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.normal, this.constant );
        _bV3V3( s, 4, line.start, line.end );
        return shimPlaneIntersectLine() ? _bGetV3( s, _B_OUT, target ) : null;
    }
    intersectsLine( line ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.normal, this.constant );
        _bV3V3( s, 4, line.start, line.end );
        return shimPlaneIntersectsLine();
    }
    intersectsBox( box ) {
        return box.intersectsPlane( this );
    }
    intersectsSphere( sphere ) {
        return sphere.intersectsPlane( this );
    }
    coplanarPoint( target ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.normal, this.constant );
        shimPlaneCoplanarPoint();
        return _bGetV3( s, _B_OUT, target );
    }
    applyMatrix4( matrix, optionalNormalMatrix ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.normal, this.constant );
        _bMat( s, 4, matrix );
        s[ 20 ] = optionalNormalMatrix ? 1 : 0;
        if ( optionalNormalMatrix ) _bMat( s, 21, optionalNormalMatrix );
        shimPlaneApplyMatrix4();
        return _bGetPlane( s, 0, this );
    }
    translate( offset ) {
        const s = _shimScratch();
        _bV3N( s, 0, this.normal, this.constant );
        _bV3( s, 4, offset );
        shimPlaneTranslate();
        return _bGetPlane( s, 0, this );
    }
    equals( plane ) {
        return plane.normal.equals( this.normal ) && ( plane.constant === this.constant );
    }
    clone() {
        return new this.constructor().copy( this );
    }
}
export class Triangle {
    constructor( a = new Vector3(), b = new Vector3(), c = new Vector3() ) {
        this.a = a;
        this.b = b;
        this.c = c;
    }
    static getNormal( a, b, c, target ) {
        const s = _shimScratch();
        _bTri( s, 0, a, b, c );
        shimTriangleGetNormal();
        return _bGetV3( s, _B_OUT, target );
    }
    // barycentric coordinates; based on: http://www.blackpawn.com/texts/pointinpoly/default.html
    static getBarycoord( point, a, b, c, target ) {
        const s = _shimScratch();
        _bTri( s, 0, a, b, c );
        _bV3( s, 9, point );
        const ok = shimTriangleGetBarycoord();
        _bGetV3( s, _B_OUT, target );
        return ok ? target : null;
    }
    static containsPoint( point, a, b, c ) {
        const s = _shimScratch();
        _bTri( s, 0, a, b, c );
        _bV3( s, 9, point );
        return shimTriangleContainsPoint();
    }
    static getInterpolation( point, p1, p2, p3, v1, v2, v3, target ) {
        const s = _shimScratch();
        _bTri( s, 0, p1, p2, p3 );
        _bV3( s, 9, point );
        _bV4( s, 12, v1 );
        _bV4( s, 16, v2 );
        _bV4( s, 20, v3 );
        const ok = shimTriangleGetInterpolation();
        target.x = s[ _B_OUT ];
        target.y = s[ _B_OUT + 1 ];
        if ( 'z' in target ) target.z = s[ _B_OUT + 2 ];
        if ( 'w' in target ) target.w = s[ _B_OUT + 3 ];
        return ok ? target : null;
    }
    static isFrontFacing( a, b, c, direction ) {
        const s = _shimScratch();
        _bTri( s, 0, a, b, c );
        _bV3( s, 9, direction );
        return shimTriangleIsFrontFacing();
    }
    set( a, b, c ) {
        this.a.copy( a );
        this.b.copy( b );
        this.c.copy( c );
        return this;
    }
    setFromPointsAndIndices( points, i0, i1, i2 ) {
        this.a.copy( points[ i0 ] );
        this.b.copy( points[ i1 ] );
        this.c.copy( points[ i2 ] );
        return this;
    }
    setFromAttributeAndIndices( attribute, i0, i1, i2 ) {
        this.a.fromBufferAttribute( attribute, i0 );
        this.b.fromBufferAttribute( attribute, i1 );
        this.c.fromBufferAttribute( attribute, i2 );
        return this;
    }
    clone() {
        return new this.constructor().copy( this );
    }
    copy( triangle ) {
        this.a.copy( triangle.a );
        this.b.copy( triangle.b );
        this.c.copy( triangle.c );
        return this;
    }
    getArea() {
        _bTri( _shimScratch(), 0, this.a, this.b, this.c );
        return shimTriangleGetArea();
    }
    getMidpoint( target ) {
        const s = _shimScratch();
        _bTri( s, 0, this.a, this.b, this.c );
        shimTriangleGetMidpoint();
        return _bGetV3( s, _B_OUT, target );
    }
    getNormal( target ) {
        return Triangle.getNormal( this.a, this.b, this.c, target );
    }
    getPlane( target ) {
        return target.setFromCoplanarPoints( this.a, this.b, this.c );
    }
    getBarycoord( point, target ) {
        return Triangle.getBarycoord( point, this.a, this.b, this.c, target );
    }
    getInterpolation( point, v1, v2, v3, target ) {
        return Triangle.getInterpolation( point, this.a, this.b, this.c, v1, v2, v3, target );
    }
    containsPoint( point ) {
        return Triangle.containsPoint( point, this.a, this.b, this.c );
    }
    isFrontFacing( direction ) {
        return Triangle.isFrontFacing( this.a, this.b, this.c, direction );
    }
    intersectsBox( box ) {
        return box.intersectsTriangle( this );
    }
    closestPointToPoint( p, target ) {
        const s = _shimScratch();
        _bTri( s, 0, this.a, this.b, this.c );
        _bV3( s, 9, p );
        shimTriangleClosestPointToPoint();
        return _bGetV3( s, _B_OUT, target );
    }
    equals( triangle ) {
        return triangle.a.equals( this.a ) && triangle.b.equals( this.b ) && triangle.c.equals( this.c );
    }
}
export class Frustum {
    constructor( p0 = new Plane(), p1 = new Plane(), p2 = new Plane(), p3 = new Plane(), p4 = new Plane(), p5 = new Plane() ) {
        this.planes = [ p0, p1, p2, p3, p4, p5 ];
    }
    set( p0, p1, p2, p3, p4, p5 ) {
        const planes = this.planes;
        planes[ 0 ].copy( p0 );
        planes[ 1 ].copy( p1 );
        planes[ 2 ].copy( p2 );
        planes[ 3 ].copy( p3 );
        planes[ 4 ].copy( p4 );
        planes[ 5 ].copy( p5 );
        return this;
    }
    copy( frustum ) {
        return this.set( ...frustum.planes );
    }
    setFromProjectionMatrix( m, coordinateSystem = 2000 ) {
        const s = _shimScratch();
        _bMat( s, 0, m );
        s[ 16 ] = coordinateSystem;
        if ( ! shimFrustumSetFromProjectionMatrix() ) {
            throw new Error( 'THREE.Frustum.setFromProjectionMatrix(): Invalid coordinate system: ' + coordinateSystem );
        }
        return _bGetFrustum( s, _B_OUT, this );
    }
    intersectsObject( object ) {
        let sphere;
        if ( object.boundingSphere !== undefined ) {
            if ( object.boundingSphere === null ) object.computeBoundingSphere();
            sphere = object.boundingSphere;
        } else {
            sphere = _geometryBoundingSphere( _boundsGeometryOf( object ) );
        }
        // `intersectsSphere( sphere.clone().applyMatrix4( object.matrixWorld ) )`
        const s = _shimScratch();
        _bFrustum( s, 0, this );
        _bV3N( s, 24, sphere.center, sphere.radius );
        _bMat( s, 28, object.matrixWorld );
        return shimFrustumIntersectsSphereTransformed();
    }
    intersectsSprite( sprite ) {
        const s = _shimScratch();
        _bFrustum( s, 0, this );
        _bMat( s, 24, sprite.matrixWorld );
        return shimFrustumIntersectsSprite();
    }
    intersectsSphere( sphere ) {
        const s = _shimScratch();
        _bFrustum( s, 0, this );
        _bV3N( s, 24, sphere.center, sphere.radius );
        return shimFrustumIntersectsSphere();
    }
    intersectsBox( box ) {
        const s = _shimScratch();
        _bFrustum( s, 0, this );
        _bBox3( s, 24, box );
        return shimFrustumIntersectsBox();
    }
    containsPoint( point ) {
        const s = _shimScratch();
        _bFrustum( s, 0, this );
        _bV3( s, 24, point );
        return shimFrustumContainsPoint();
    }
    clone() {
        return new this.constructor().copy( this );
    }
}
export class Spherical {
    constructor( radius = 1, phi = 0, theta = 0 ) {
        this.radius = radius;
        this.phi = phi; // polar angle
        this.theta = theta; // azimuthal angle
        return this;
    }
    set( radius, phi, theta ) {
        this.radius = radius;
        this.phi = phi;
        this.theta = theta;
        return this;
    }
    copy( other ) {
        this.radius = other.radius;
        this.phi = other.phi;
        this.theta = other.theta;
        return this;
    }
    // restrict phi to be between EPS and PI-EPS
    makeSafe() {
        this.phi = shimSphericalMakeSafe( this.phi );
        return this;
    }
    setFromVector3( v ) {
        return this.setFromCartesianCoords( v.x, v.y, v.z );
    }
    setFromCartesianCoords( x, y, z ) {
        shimSphericalSetFromCartesianCoords( x, y, z );
        const s = _shimScratch();
        this.radius = s[ _B_OUT ];
        this.phi = s[ _B_OUT + 1 ];
        this.theta = s[ _B_OUT + 2 ];
        return this;
    }
    clone() {
        return new this.constructor().copy( this );
    }
}
export class Cylindrical {
    constructor( radius = 1, theta = 0, y = 0 ) {
        this.radius = radius; // distance from the origin to a point in the x-z plane
        this.theta = theta; // counterclockwise angle in the x-z plane measured in radians from the positive z-axis
        this.y = y; // height above the x-z plane
        return this;
    }
    set( radius, theta, y ) {
        this.radius = radius;
        this.theta = theta;
        this.y = y;
        return this;
    }
    copy( other ) {
        this.radius = other.radius;
        this.theta = other.theta;
        this.y = other.y;
        return this;
    }
    setFromVector3( v ) {
        return this.setFromCartesianCoords( v.x, v.y, v.z );
    }
    setFromCartesianCoords( x, y, z ) {
        shimCylindricalSetFromCartesianCoords( x, y, z );
        const s = _shimScratch();
        this.radius = s[ _B_OUT ];
        this.theta = s[ _B_OUT + 1 ];
        this.y = s[ _B_OUT + 2 ];
        return this;
    }
    clone() {
        return new this.constructor().copy( this );
    }
}
export class Line3 {
    constructor( start = new Vector3(), end = new Vector3() ) {
        this.start = start;
        this.end = end;
    }
    set( start, end ) {
        this.start.copy( start );
        this.end.copy( end );
        return this;
    }
    copy( line ) {
        this.start.copy( line.start );
        this.end.copy( line.end );
        return this;
    }
    getCenter( target ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.start, this.end );
        shimLine3GetCenter();
        return _bGetV3( s, _B_OUT, target );
    }
    delta( target ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.start, this.end );
        shimLine3Delta();
        return _bGetV3( s, _B_OUT, target );
    }
    distanceSq() {
        _bV3V3( _shimScratch(), 0, this.start, this.end );
        return shimLine3DistanceSq();
    }
    distance() {
        _bV3V3( _shimScratch(), 0, this.start, this.end );
        return shimLine3Distance();
    }
    at( t, target ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.start, this.end );
        s[ 6 ] = t;
        shimLine3At();
        return _bGetV3( s, _B_OUT, target );
    }
    closestPointToPointParameter( point, clampToLine ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.start, this.end );
        _bV3( s, 6, point );
        s[ 9 ] = clampToLine ? 1 : 0;
        return shimLine3ClosestPointToPointParameter();
    }
    closestPointToPoint( point, clampToLine, target ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.start, this.end );
        _bV3( s, 6, point );
        s[ 9 ] = clampToLine ? 1 : 0;
        shimLine3ClosestPointToPoint();
        return _bGetV3( s, _B_OUT, target );
    }
    applyMatrix4( matrix ) {
        const s = _shimScratch();
        _bV3V3( s, 0, this.start, this.end );
        _bMat( s, 6, matrix );
        shimLine3ApplyMatrix4();
        _bGetV3( s, 0, this.start );
        _bGetV3( s, 3, this.end );
        return this;
    }
    equals( line ) {
        return line.start.equals( this.start ) && line.end.equals( this.end );
    }
    clone() {
        return new this.constructor().copy( this );
    }
}
// Scratch values of the math classes above (three.js keeps the same ones at
// module level), declared once every class they construct exists.
const _v3_vector = new Vector3();
const _v3_quaternion = new Quaternion();
const _box3_box = new Box3();

// ---- Bounds from scene data (Rust: `src/wasm/math.rs`) ----
/// three.js's shared Sprite geometry (a unit quad), for the bounds of a
/// sprite — the shim's Sprite draws it in Rust and has no geometry of its own.
let _spriteBoundsGeometry = null;
/// The geometry three.js would read an object's bounds from.
function _boundsGeometryOf( object ) {
    if ( object.geometry !== undefined ) return object.geometry;
    if ( object.isSprite !== true ) return undefined;
    if ( _spriteBoundsGeometry === null ) {
        _spriteBoundsGeometry = new BufferGeometry();
        _spriteBoundsGeometry.setAttribute( 'position', new BufferAttribute( new Float32Array( shimGeomQuadCorners() ), 3 ) );
    }
    return _spriteBoundsGeometry;
}
/// `geometry.getAttribute( 'position' ) !== undefined`, for a built-in whose
/// positions live in Rust too.
function _boundsHavePositions( geometry ) {
    if ( geometry === null ) return false;
    if ( geometry.attributes !== undefined ) return geometry.attributes.position !== undefined;
    return _wasmGeometryOf( geometry ) !== null;
}
/// `BufferGeometry.computeBoundingBox()` over the geometry's Rust build.
function _computeGeometryBox( geometry, target ) {
    const b = _wasmGeometryOf( geometry )?.threeBoundingBox();
    if ( b === undefined ) return target.makeEmpty();
    target.min.set( b[ 0 ], b[ 1 ], b[ 2 ] );
    target.max.set( b[ 3 ], b[ 4 ], b[ 5 ] );
    return target;
}
/// `BufferGeometry.computeBoundingSphere()` over the geometry's Rust build
/// (the sphere is left as it is without positions, as in three.js).
function _computeGeometrySphere( geometry, target ) {
    const s = _wasmGeometryOf( geometry )?.threeBoundingSphere();
    if ( s !== undefined ) {
        target.center.set( s[ 0 ], s[ 1 ], s[ 2 ] );
        target.radius = s[ 3 ];
    }
    return target;
}
/// `geometry.boundingBox`, computed when null (as three.js does before
/// reading it); a built-in geometry without the method caches one too.
function _geometryBoundingBox( geometry ) {
    if ( geometry.boundingBox === null || geometry.boundingBox === undefined ) {
        if ( typeof geometry.computeBoundingBox === 'function' ) geometry.computeBoundingBox();
        else geometry.boundingBox = _computeGeometryBox( geometry, new Box3() );
    }
    return geometry.boundingBox;
}
function _geometryBoundingSphere( geometry ) {
    if ( geometry.boundingSphere === null || geometry.boundingSphere === undefined ) {
        if ( typeof geometry.computeBoundingSphere === 'function' ) geometry.computeBoundingSphere();
        else geometry.boundingSphere = _computeGeometrySphere( geometry, new Sphere() );
    }
    return geometry.boundingSphere;
}
const _skinBoundsMatrix = new Matrix4();
// InstancedMesh.computeBoundingBox / computeBoundingSphere scratch.
/// The bounds of an object's vertices one by one, from its mirrored node
/// (`WebScene.vertexBounds`): `mode` 0 a box `[min, max]`, 1 a sphere
/// `[center, radius]`; placed by `matrix` when given. A mesh's vertices are
/// three.js's `getVertexPosition`: morphed by `morphTargetInfluences` and,
/// for a SkinnedMesh, skinned by its bones' current `matrixWorld`.
/// Undefined when the node has no positions.
function _objectVertexBounds( object, mode, matrix ) {
    const handle = object._handle;
    if ( ! handle ) return undefined;
    const elements = matrix ? Float64Array.from( matrix.elements ) : undefined;
    let influences, skin;
    if ( object.isMesh === true ) {
        const mi = object.morphTargetInfluences;
        if ( mi ) influences = Float64Array.from( mi );
        const skeleton = object.isSkinnedMesh === true ? object.skeleton : undefined;
        if ( skeleton ) {
            const bones = skeleton.bones;
            skin = new Float64Array( 32 + bones.length * 16 );
            skin.set( object.bindMatrix.elements, 0 );
            skin.set( object.bindMatrixInverse.elements, 16 );
            for ( let i = 0, at = 32; i < bones.length; i ++, at += 16 ) { // glue: marshal
                _skinBoundsMatrix.multiplyMatrices( bones[ i ].matrixWorld, skeleton.boneInverses[ i ] ).toArray( skin, at );
            }
        }
    }
    return object._m.graph.w.vertexBounds( handle, mode, elements, influences, skin );
}


// ---- Geometries ----
export class BoxLineGeometry { constructor(w = 1, h = 1, d = 1) { this._w = WebGeometry.boxLine(w, h, d); } }

// ---- Materials ----
function _matColor(opts) {
    if (typeof opts === 'object' && opts !== null && 'color' in opts) return _color(opts.color);
    return _color(opts);
}
// Apply `opts.map` (a Texture / DataTexture) to a WebMaterial. three.js's
// MeshBasic/Standard/Physical/Sprite all accept `{ map: tex }`; we route to
// either setMap (Texture) or setMapData (DataTexture) based on which wasm
// handle the JS class is wrapping.
function _applyMap(w, opts) {
    if (!opts || !opts.map) return;
    const t = opts.map;
    _applyTextureColorSpace(t);
    // Sync the texture's filter/wrap and uv matrix to the wasm Texture before
    // binding it.
    _syncTextureFilters(t);
    _syncTextureUv(t);
    // CanvasTexture also wraps a WebDataTexture; route either via setMapData.
    if (t?._w instanceof WebDataTexture || t instanceof DataTexture || t instanceof CanvasTexture) w.setMapData(t._w);
    else if (t instanceof Texture) w.setMap(t._w);
}
// Translate three.js's numeric filter/wrap constants to our compact
// (mag, min, wrap_s, wrap_t) enum and push to the wasm Texture.
function _syncTextureFilters(t) {
    if (!t?._w?.setFilters) return false;
    // three.js's own constants: wasm reads the filters (all six `minFilter`s,
    // mipmapped or not) and wraps as three.js defines them.
    const codes = [t.magFilter ?? 1006, t.minFilter ?? 1008, t.wrapS ?? 1001, t.wrapT ?? 1001];
    const last = t._filtersSynced;
    if (last && last.w === t._w && shimSameNumbers(last.codes, codes, codes.length)) return false;
    t._filtersSynced = { w: t._w, codes };
    t._w.setFilters(...codes);
    return true;
}
// The top two rows of three.js's `Texture.matrix` for `t`: `offset`, `repeat`,
// `rotation` and `center` through `Matrix3.setUvTransform`, or `t.matrix`
// itself with `matrixAutoUpdate` off. Canvas and video pixels arrive top row
// first, so with `flipY` (their default) v is read the other way up — what
// three.js's flip on upload does.
function _textureUvRows(t) {
    const m = t.matrixAutoUpdate === false ? t.matrix?.elements : undefined;
    return shimTextureUvRows(m, t.offset?.x ?? 0, t.offset?.y ?? 0, t.repeat?.x ?? 1, t.repeat?.y ?? 1,
        t.center?.x ?? 0, t.center?.y ?? 0, t.rotation ?? 0, !!t._topRowFirst && t.flipY !== false);
}
// Push `t`'s uv matrix to its wasm texture if it changed since the last push
// (or the wasm texture was replaced); whether it did.
function _syncTextureUv(t) {
    const w = t?._w;
    if (!w?.setUvMatrix) return false;
    const rows = _textureUvRows(t);
    const last = t._uvSynced;
    if (last && last.w === w && shimSameNumbers(last.rows, rows, rows.length)) return false;
    t._uvSynced = { w, rows };
    w.setUvMatrix(...rows);
    // A replaced wasm texture (a loader's image arriving) starts on `uv`.
    if (t._channel) w.setChannel?.(t._channel);
    return true;
}
// three.js reads every texture's matrix each frame, so `map.offset.x += 0.01`
// scrolls a map with no `needsUpdate`; and it sets a texture's filter and wrap
// when it first uploads it, so changes made before the first render apply
// without one. Before each render: any map of `material` whose matrix moved,
// or that has not been drawn yet and whose sampler state changed, is pushed
// and re-bound wherever it is held.
// Which slots are pushed and re-bound is decided in Rust
// (`three_shim::materials::texture_rebind_slots` and friends).
function _syncMaterialTextures(material) {
    if (_syncEnvRotation(material)) _materialChanged(material);
    const texs = [];
    for (const key of material?._mapKeys ?? []) texs.push(material[key]);
    const held = new Uint8Array(texs.length), drawn = new Uint8Array(texs.length);
    for (let i = 0; i < texs.length; i++) { held[i] = !!texs[i]; drawn[i] = !!texs[i]?._drawn; }
    const uv = new Uint8Array(texs.length), filters = new Uint8Array(texs.length);
    for (const i of shimTextureUvSyncSlots(held)) uv[i] = _syncTextureUv(texs[i]);
    for (const i of shimTextureFilterSyncSlots(held, drawn)) { // glue: marshal
        filters[i] = _syncTextureFilters(texs[i]);
        texs[i]._drawn = true;
    }
    for (const i of shimTextureRebindSlots(uv, filters)) _rebindTexture(texs[i]); // glue: marshal
}

// Apply the cross-material `transparent`/`opacity`/`wireframe`/`emissive`
// flags, mirroring three.js's MeshXxxMaterial constructor options.
function _applyCommon(w, opts) {
    if (!opts || typeof opts !== 'object') return;
    if (typeof opts.opacity === 'number') w.setOpacity(opts.opacity);
    if (opts.transparent === true) w.setTransparent(true);
    if (opts.wireframe === true && w.setWireframe) w.setWireframe(true);
    if ('emissive' in opts && w.setEmissive) w.setEmissive(_color(opts.emissive));
    if (typeof opts.emissiveIntensity === 'number' && w.setEmissiveIntensity) {
        w.setEmissiveIntensity(opts.emissiveIntensity);
    }
}
// Mix Material's cross-cutting fields (onBeforeCompile, userData, uuid, …)
// into any concrete material class. Idempotent.
function _initMaterialBase(self, opts = {}) {
    // Push side through to wasm so BackSide / DoubleSide route to the no-cull
    // triangle pipeline. (FrontSide is the default; no setter needed.)
    // `opts` over three.js's defaults (`alphaTest` and `transparent` then fall
    // back to what the material already holds).
    const base = shimMaterialBaseOptions(opts, self.alphaTest,
        typeof self.transparent === 'boolean' ? self.transparent : undefined);
    if (base.side !== 0 && self._w?.setSide) {
        self._w.setSide(base.side);
    }
    self.uuid = self.uuid || MathUtils.generateUUID();
    self.name = opts.name ?? self.name ?? '';
    self.userData = self.userData || {};
    // three.js clipping, read by the renderer every frame (`_syncClipPlane`);
    // `clipIntersection` / `clipShadows` are kept for code that reads them.
    if (self.clippingPlanes === undefined) self.clippingPlanes = opts.clippingPlanes ?? null;
    if (self.clipIntersection === undefined) self.clipIntersection = base.clipIntersection;
    if (self.clipShadows === undefined) self.clipShadows = base.clipShadows;
    self.onBeforeCompile = self.onBeforeCompile || null;
    // three.js `alphaTest` and `transparent`, live: the wasm material takes
    // them when they change. `transparent` always goes across as three.js's
    // flag, so an opaque material at `opacity < 1` stays opaque, as in three.js.
    if (!Object.getOwnPropertyDescriptor(self, 'alphaTest')?.get) {
        let alphaTest = base.alphaTest;
        Object.defineProperty(self, 'alphaTest', {
            get: () => alphaTest,
            set: (v) => {
                const next = Number(v) || 0;
                if (next === alphaTest) return;
                alphaTest = next;
                self._w?.setAlphaTest?.(alphaTest);
                _materialChanged(self);
            },
            enumerable: true, configurable: true,
        });
        if (alphaTest > 0) self._w?.setAlphaTest?.(alphaTest);
    }
    if (!Object.getOwnPropertyDescriptor(self, 'transparent')?.get) {
        let transparent = base.transparent;
        Object.defineProperty(self, 'transparent', {
            get: () => transparent,
            set: (v) => {
                const next = !!v;
                if (next === transparent) return;
                transparent = next;
                self._w?.setTransparent?.(transparent);
                _materialChanged(self);
            },
            enumerable: true, configurable: true,
        });
        self._w?.setTransparent?.(transparent);
    }
    const initColor = (typeof opts === 'object' && opts && 'color' in opts) ? opts.color : 0xffffff;
    // three.js copies a Color it is given (`material.color.set(color)`).
    self.color = initColor?.isColor ? new Color(initColor.r, initColor.g, initColor.b) : new Color(initColor);
    // three.js `emissive`, on the materials whose wasm side takes one.
    if (self.emissive === undefined && (self instanceof MeshStandardMaterial || self instanceof MeshPhysicalMaterial
        || self instanceof MeshLambertMaterial)) {
        self.emissive = new Color(('emissive' in opts && opts.emissive != null) ? opts.emissive : 0x000000);
    }
    // `color` / `emissive` are plain three.js Colors, mutated in place by user
    // code; what the wasm material was last given is remembered here and
    // compared at each render (`_syncMaterialColors`), as three.js re-reads
    // its uniforms every frame.
    const colorKeys = shimColorSlotKeys(), colorSetters = shimColorSlotSetters();
    const isColor = new Uint32Array(colorKeys.length);
    for (let i = 0; i < colorKeys.length; i++) isColor[i] = self[colorKeys[i]]?.isColor === true;
    self._wColors = [];
    for (const i of shimFlagged(isColor)) { // glue: marshal
        const c = self[colorKeys[i]];
        self._wColors.push({ key: colorKeys[i], setter: colorSetters[i], obj: c, r: c.r, g: c.g, b: c.b });
    }
    // three.js `polygonOffset` / `polygonOffsetFactor` / `polygonOffsetUnits`,
    // forwarded to the wasm material whenever one of them changes.
    if (!Object.getOwnPropertyDescriptor(self, 'polygonOffset')) {
        const po = { on: base.polygonOffset, factor: base.polygonOffsetFactor, units: base.polygonOffsetUnits };
        const push = () => self._w?.setPolygonOffset?.(po.on, po.factor, po.units);
        for (const [k, f] of [['polygonOffset', 'on'], ['polygonOffsetFactor', 'factor'], ['polygonOffsetUnits', 'units']]) { // glue: marshal
            Object.defineProperty(self, k, {
                get: () => po[f],
                set: (v) => { po[f] = f === 'on' ? !!v : Number(v) || 0; push(); },
                enumerable: true, configurable: true,
            });
        }
        if (po.on) push();
    }
    // three.js `depthTest` / `depthWrite` / `depthFunc` / `colorWrite`: the
    // wasm material's pipeline state, pushed whenever one of them changes
    // (and again by anything that rebuilds `_w`, via `_pushRenderState`).
    // three.js's defaults go across as they are — a transparent material
    // writes depth unless `depthWrite` is false, as in three.js.
    if (!Object.getOwnPropertyDescriptor(self, 'depthTest')) {
        const rs = {
            depthTest: base.depthTest,
            depthWrite: base.depthWrite,
            depthFunc: base.depthFunc,
            colorWrite: base.colorWrite,
        };
        self._pushRenderState = () => {
            self._w?.setRenderState?.(rs.depthTest, rs.depthWrite, rs.depthFunc, rs.colorWrite);
            // A rebuilt wasm material starts from defaults: carry these too.
            self._w?.setAlphaTest?.(self.alphaTest ?? 0);
            if (typeof self.transparent === 'boolean') self._w?.setTransparent?.(self.transparent);
        };
        for (const k of Object.keys(rs)) { // glue: marshal
            Object.defineProperty(self, k, {
                get: () => rs[k],
                set: (v) => {
                    const next = k === 'depthFunc' ? Number(v) : !!v;
                    if (next === rs[k]) return;
                    rs[k] = next;
                    self._pushRenderState();
                    _materialChanged(self);
                },
                enumerable: true, configurable: true,
            });
        }
        self._pushRenderState();
    }
    // three.js `toneMapped`, forwarded to the wasm material when it changes.
    if (!Object.getOwnPropertyDescriptor(self, 'toneMapped')) {
        let toneMapped = base.toneMapped;
        Object.defineProperty(self, 'toneMapped', {
            get: () => toneMapped,
            set: (v) => { toneMapped = !!v; self._w?.setToneMapped?.(toneMapped); _materialChanged(self); },
            enumerable: true, configurable: true,
        });
        if (!toneMapped) self._w?.setToneMapped?.(false);
    }
    self.blending = base.blending;
    self.side = base.side;
    self.opacity = base.opacity;
    self.visible = base.visible;
    self.wireframe = base.wireframe;
    self.version = 0;
    // three.js `material.needsUpdate = true`: the objects drawn with it take its
    // current wasm state at the next sync.
    Object.defineProperty(self, 'needsUpdate', {
        get() { return false; },
        set(v) {
            if (v !== true) return;
            self.version = shimMaterialNextVersion(self.version);
            // `opacity` is a plain field (an animation track writes it, then
            // sets needsUpdate): the material re-reads it here.
            if (typeof self.opacity === 'number' && self._w?.setOpacity && !Object.getOwnPropertyDescriptor(self, 'opacity')?.set) {
                self._w.setOpacity(self.opacity);
            }
            _materialChanged(self);
        },
        configurable: true,
    });
    self._compiledOnce = false;
    // Provide `_runOnBeforeCompile` and `customProgramCacheKey` so calling
    // them on any material is safe regardless of class inheritance.
    if (!self._runOnBeforeCompile) {
        self._runOnBeforeCompile = function () {
            if (typeof this.onBeforeCompile !== 'function' || this._compiledOnce) return;
            const shader = { uniforms: { ...this.uniforms || {} }, vertexShader: '/* threers wgsl */', fragmentShader: '/* threers wgsl */', defines: {} };
            try { this.onBeforeCompile(shader, this); } catch (_e) {}
            this.userData.shader = shader;
            this.uniforms = shader.uniforms;
            this._compiledOnce = true;
        };
    }
    if (!self.customProgramCacheKey) self.customProgramCacheKey = () => self.uuid;
    if (!self.dispose) self.dispose = () => {};
    return self;
}
/**
 * A custom-shader material.
 *
 * three.js's `ShaderMaterial` takes GLSL; this takes **WGSL**, compiled against
 * the renderer's own preamble, so `VsOut`, the `frame` and `mesh` uniforms,
 * `sample_env_cube`, `apply_tone_mapping` and `framebuffer_encode` are all in
 * scope. That is not a drop-in for a three.js shader — the language is
 * different — but it is the same place in the API, and until now there was no
 * place at all.
 *
 *     const m = new THREE.ShaderMaterial({
 *       fragment: `
 *         @fragment
 *         fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
 *           let tint = u_data.data[0].rgb;
 *           return vec4<f32>(framebuffer_encode(apply_tone_mapping(tint)), 1.0);
 *         }`,
 *       uniforms: [1.0, 0.3, 0.1, 1.0],
 *     });
 *     scene.add(new THREE.Mesh(geometry, m));
 *
 * `vertex` replaces the vertex stage with `@vertex fn vs_custom`, for anything
 * whose position has to be computed rather than read. `storage0`..`storage2`
 * are flat float arrays, read in the shader as `s0(i)`/`s1(i)`/`s2(i)` — use
 * those rather than `u_s0[i]`, because WebGL2 has no storage buffers and the
 * accessors fall back to a texture there while a raw index will not compile.
 */
export class ShaderMaterial {
    constructor(opts = {}) {
        // A bare string is the common case and reads better than `{fragment}`.
        const o = typeof opts === 'string' ? { fragment: opts } : (opts || {});
        this._sm = new WebShaderMaterial(o.fragment ?? o.fragmentShader ?? '');
        // The vertex stage, an array `uniforms` (three.js's `{ name: { value } }`
        // has no meaning against a WGSL uniform block and stays JS-side),
        // `storage0`..`storage2`, and the pipeline flags: transparent,
        // opacity, side, depthWrite, screenSpace and three.js `alphaToCoverage`
        // (the WGSL returns `coverage_alpha(c)`, or its samples through
        // `frag_out`).
        shimShaderMaterialApply(this._sm, o);
        // three.js Data3DTextures for u_vol0 / u_vol1 (uploaded on the GPU the
        // renderer opened — at once if it exists, else on the first render)
        this._volumes = new Array(shimShaderVolumeSlots()).fill(null);
        this._volumeSent = new Array(shimShaderVolumeSlots()).fill(null);
        const volumes = (o.volumes ?? []).slice(0, this._volumes.length);
        for (let i = 0; i < volumes.length; i++) this._volumes[i] = volumes[i] ?? null;
        // three.js Textures for u_tex0..u_tex3 (bound once their image exists)
        this._textures = new Array(4).fill(null);
        this._textureSent = new Array(4).fill(null);
        const textures = (o.textures ?? []).slice(0, 4);
        for (let i = 0; i < textures.length; i++) this._textures[i] = textures[i] ?? null;
        this._w = this._sm.material();
        // The surface three.js code reads off a material, kept so existing code
        // does not throw on a property access.
        this.uniforms = o.uniforms ?? {};
        this.vertexShader = o.vertex ?? o.vertexShader ?? '';
        this.fragmentShader = o.fragment ?? o.fragmentShader ?? '';
        this.defines = o.defines ?? {};
        this.transparent = !!o.transparent;
        this.isShaderMaterial = true;
        _initMaterialBase(this, o);
        this._syncVolumes();
        this._syncTextures();
    }

    /// Bind a three.js `Texture` (an image, canvas, video or `DataTexture`)
    /// as `u_tex{slot}` (0-3), sampled with `u_samp`; `null` unbinds it.
    setTexture(slot, texture) {
        if (!(slot >= 0 && slot < 4)) throw new RangeError('ShaderMaterial texture slots are 0 to 3');
        this._textures[slot] = texture ?? null;
        this._syncTextures();
        return this;
    }

    /// Bind what changed since the last call: a new texture in a slot, one
    /// whose image has arrived or been replaced (`needsUpdate`), or a slot
    /// cleared. Run every render by the renderer, as `_syncVolumes` is.
    _syncTextures() {
        const n = this._textures.length;
        const present = new Uint8Array(n), sent = new Uint8Array(n), same = new Uint8Array(n);
        for (let i = 0; i < n; i++) {
            present[i] = !!this._textures[i]?._w;
            sent[i] = !!this._textureSent[i];
            same[i] = present[i] && this._textureSent[i]?.w === this._textures[i]._w
                && this._textureSent[i]?.version === this._textures[i].version;
        }
        let changed = false;
        for (const i of shimVolumeClearSlots(present, sent)) { // glue: marshal
            this._sm.clearTexture(i);
            this._textureSent[i] = null;
            changed = true;
        }
        for (const i of shimVolumeUploadSlots(present, same)) { // glue: marshal
            this._bindTexture(i);
            changed = true;
        }
        if (changed) {
            this._w = this._sm.material();
            this._pushRenderState?.();
            _materialChanged(this);
        }
    }

    _bindTexture(i) {
        const t = this._textures[i];
        if (t._w instanceof WebDataTexture) this._sm.setTextureData(i, t._w);
        else this._sm.setTexture(i, t._w);
        this._textureSent[i] = { w: t._w, version: t.version };
    }

    /// Bind a `Data3DTexture` as `u_vol0` (`slot` 0) or `u_vol1` (1); `null`
    /// unbinds it. 8-bit red or RGBA, or one-channel float (kept as half
    /// float, the float format every GPU filters).
    setVolume(slot, texture) {
        if (slot !== 0 && slot !== 1) throw new RangeError('ShaderMaterial volume slots are 0 and 1');
        this._volumes[slot] = texture ?? null;
        this._syncVolumes();
        return this;
    }

    /// Upload what changed since the last call: a new texture in a slot, a
    /// `needsUpdate`, or a slot cleared. Run every render by the renderer, so
    /// a volume set before the renderer existed lands on its first frame.
    _syncVolumes() {
        // Per slot: holding a texture, one sent, and the same one at the same
        // version as sent; which to clear and which to upload, decided in Rust.
        const n = this._volumes.length;
        const present = new Uint8Array(n), sent = new Uint8Array(n), same = new Uint8Array(n);
        for (let i = 0; i < n; i++) {
            present[i] = !!this._volumes[i];
            sent[i] = !!this._volumeSent[i];
            same[i] = !!this._volumes[i] && this._volumeSent[i]?.tex === this._volumes[i]
                && this._volumeSent[i]?.version === this._volumes[i].version;
        }
        let changed = false;
        for (const i of shimVolumeClearSlots(present, sent)) { // glue: marshal
            this._sm.clearVolume(i);
            this._volumeSent[i] = null;
            changed = true;
        }
        for (const i of shimVolumeUploadSlots(present, same)) changed = this._uploadVolume(i) || changed; // glue: marshal
        if (changed) {
            this._w = this._sm.material();
            this._pushRenderState?.();
            _materialChanged(this);
        }
    }

    /// Upload slot `i`'s texture; whether it went up.
    _uploadVolume(i) {
        const t = this._volumes[i];
        const { data, width, height, depth } = t.image ?? {};
        // three.js RepeatWrapping on the first volume: sample both repeating
        if (i === 0) this._sm.setVolumeWrap(t.wrapS ?? 1001); // 1001: ClampToEdgeWrapping
        try {
            if (shimVolumeIsF32(t.type, data instanceof Float32Array)) {
                this._sm.setVolumeF32(i, data instanceof Float32Array ? data : Float32Array.from(data), width, height, depth);
            } else {
                const u8 = ArrayBuffer.isView(data) ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength) : Uint8Array.from(data);
                this._sm.setVolume(i, u8, width, height, depth, shimVolumeChannels(t.format));
            }
        } catch (e) {
            // no renderer yet: try again next render; anything else is the
            // data's fault and would only repeat, so say it once
            if (!shimIsNoRendererError(String(e))) {
                console.error('[threers] Data3DTexture upload failed:', e);
                this._volumeSent[i] = { tex: t, version: t.version };
            }
            return false;
        }
        this._volumeSent[i] = { tex: t, version: t.version };
        return true;
    }

    /**
     * Compile-check the shader. Returns the error, or `null`.
     *
     * Always `null` in a browser — see `ShaderMaterial.validationAvailable()`.
     * Native builds of the crate do check, so the useful place for this is a
     * Node test rather than a page.
     */
    validate() { return this._sm.validate() ?? null; }

    /**
     * Compile-check the shader with the browser's own WGSL compiler (Tint,
     * in Chrome), on a device of its own, and resolve to the error against
     * your lines (`fragment line 12, column 9: …`), or `null`. Where there is
     * no WebGPU (Node, a WebGL2-only browser) it is `validate()`.
     */
    async validateAsync() {
        const device = await _validationDevice();
        if (!device) return this.validate();
        const info = await device.createShaderModule({ code: this._sm.moduleSource() }).getCompilationInfo();
        const types = [], lines = [], columns = [], messages = [];
        info.messages.forEach((m) => { // glue: marshal
            types.push(m.type);
            lines.push(m.lineNum);
            columns.push(m.linePos);
            messages.push(m.message);
        });
        return this._sm.describeCompileMessages(types, lines, columns, messages) ?? null;
    }

    static validationAvailable() { return WebShaderMaterial.validationAvailable(); }

    /**
     * Replace the uniform block — a flat array of up to 128 floats, four to
     * a `u_data.data[i]`.
     *
     * In place: every mesh holding this material sees it on the next frame,
     * without being handed the material again. It costs one 512-byte write.
     */
    setUniforms(values) {
        this._sm.setData(_f32(values));
        return this;
    }

    /**
     * Set float `index` of the uniform block (`index` 5 is `u_data.data[1].y`),
     * or, given an array, the floats from `index` on. In place, like
     * `setUniforms`.
     */
    setUniform(index, value) {
        if (typeof value === 'number') this._sm.setUniform(index, value);
        else this._sm.setDataRange(index, _f32(value));
        return this;
    }

    /** Replace storage slot `slot` (0-2). In place; uploaded whole, once. */
    setStorage(slot, values) {
        this._sm.setStorage(slot, _f32(values));
        return this;
    }

    /**
     * Overwrite storage slot `slot` from float `offset` on, uploading only
     * that range — for changing a few objects out of many. It writes the
     * state every mesh holding this material shares, so nothing is rebuilt
     * or handed out again.
     */
    setStorageRange(slot, offset, values) {
        this._sm.setStorageRange(slot, offset, _f32(values));
        return this;
    }

    /// three.js `uniforms: { name: { value } }`, written into the block each
    /// render (only when a value changed) and read in WGSL as
    /// `uniforms().name`. Run by the renderer, as `_syncVolumes` is.
    _syncUniforms() { this._sm.syncUniforms(this.uniforms); }

    /** The WGSL generated for the named uniforms (empty without any). */
    get uniformsWgsl() { return this._sm.uniformsWgsl(); }

    /** The uniform block as the next frame uploads it: 128 floats. */
    uniformData() { return this._sm.uniformData(); }
}

/// One WebGPU device for `ShaderMaterial.validateAsync`, made on first use;
/// null where there is no WebGPU.
let _validationDevicePromise = null;
function _validationDevice() {
    _validationDevicePromise ??= (async () => {
        const adapter = await globalThis.navigator?.gpu?.requestAdapter?.();
        return adapter ? adapter.requestDevice() : null;
    })().catch(() => null);
    return _validationDevicePromise;
}

/** A `Float32Array` view of `values`, copied only when it is not one already. */
function _f32(values) {
    return values instanceof Float32Array ? values : Float32Array.from(values);
}

/** three.js distinguishes these by whether it injects its own preamble; this
 *  renderer always does, so there is nothing to distinguish. */
export class RawShaderMaterial extends ShaderMaterial {}

export class MeshBasicMaterial {
    constructor(opts = {}) {
        this._w = WebMaterial.basic(_matColor(opts));
        _applyCommon(this._w, opts); _initMaterialBase(this, opts);
        _bindMapSlot(this, 'map', 'setMap', 'setMapData', opts.map);
        _bindMapSlot(this, 'alphaMap', 'setAlphaMap', 'setAlphaMapData', opts.alphaMap);
        _bindLightBumpSpecular(this, opts, { bump: false, specular: true });
        _bindEnvMap(this, opts);
    }
}
export class MeshLambertMaterial { constructor(opts = {}) { this._w = WebMaterial.lambert(_matColor(opts)); _applyCommon(this._w, opts); _applyLitMaps(this, opts); _initMaterialBase(this, opts); } }
// `setMap` / `setMapData`: the wasm setter's name, or a function of the wasm
// material and texture.
function _bindDataTex(w, tex, setMap, setMapData) {
    if (!tex) return;
    _applyTextureColorSpace(tex);
    _syncTextureFilters(tex);
    _syncTextureUv(tex);
    const call = (set, t) => { if (set) (typeof set === 'function' ? set(w, t) : w[set](t)); };
    // A plain Texture through `setMap`; a DataTexture or CanvasTexture (both
    // wrap a WebDataTexture), or any other wasm texture, through `setMapData`.
    if (tex instanceof Texture && !(tex._w instanceof WebDataTexture || tex instanceof DataTexture || tex instanceof CanvasTexture)) {
        call(setMap, tex._w);
    } else {
        call(tex._w && setMapData, tex._w);
    }
}

/** Planet / PBR map options used by the earth demo. */
/// three.js `roughness` / `metalness` as live properties of a standard or
/// physical material.
function _pbrScalars(mat, roughness, metalness) {
    let r = roughness, m = metalness;
    Object.defineProperty(mat, 'roughness', {
        get() { return r; },
        set(v) { r = Number(v); mat._w?.setRoughness?.(r); _materialChanged(mat); },
        configurable: true, enumerable: true,
    });
    Object.defineProperty(mat, 'metalness', {
        get() { return m; },
        set(v) { m = Number(v); mat._w?.setMetalness?.(m); _materialChanged(mat); },
        configurable: true, enumerable: true,
    });
}
// A live three.js map slot (`mat.map = next` rebinds the GPU texture). The
// texture remembers the slot, so a change to it — its image arriving, its
// `colorSpace`, `needsUpdate` — binds it again (`_rebindTexture`).
function _bindMapSlot(mat, key, setMap, setMapData, value) {
    const bind = (tex) => {
        if (key === 'map') {
            _applyMap(mat._w, { map: tex });
        } else {
            _bindDataTex(mat._w, tex, setMap, setMapData);
        }
    };
    (mat._mapKeys ??= new Set()).add(key);
    Object.defineProperty(mat, key, {
        get() { return mat[`_${key}`]; },
        set(tex) {
            const had = mat[`_${key}`];
            mat[`_${key}`] = tex ?? null;
            if (!tex) {
                // three.js `material.map = null`: the slot empties.
                if (had && mat._w?.clearMap?.(key)) _materialChanged(mat);
                return;
            }
            bind(tex);
            const ref = mat._wref ??= new WeakRef(mat);
            const slots = tex._boundIn ??= new Map();
            slots.set(`${key}:${mat.uuid ?? ''}`, { ref, key, bind });
            _materialChanged(mat);
        },
        configurable: true,
        enumerable: true,
    });
    mat[key] = value ?? null;
}
// A texture changed under the materials it is bound into: bind it again in
// each slot that still holds it (dropping the slots that moved on).
// Which slots are live is decided in Rust (`three_shim::materials::texture_live_slots`).
function _rebindTexture(tex) {
    const slots = [...(tex?._boundIn ?? [])];
    const mats = [], alive = new Uint8Array(slots.length), holds = new Uint8Array(slots.length);
    for (let i = 0; i < slots.length; i++) {
        mats[i] = slots[i][1].ref.deref();
        alive[i] = !!mats[i];
        holds[i] = mats[i]?.[slots[i][1].key] === tex;
    }
    for (const i of shimTextureStaleSlots(alive, holds)) tex._boundIn.delete(slots[i][0]); // glue: marshal
    for (const i of shimTextureLiveSlots(alive, holds)) { // glue: marshal
        slots[i][1].bind(tex);
        _materialChanged(mats[i]);
    }
}
// three.js `texture.colorSpace`: an sRGB colour map is decoded by the sampler;
// none (the default) or linear is read as it is.
function _applyTextureColorSpace(t) {
    if (t && typeof t.colorSpace === 'string') t._w?.setSrgb?.(t.colorSpace === 'srgb');
}
// three.js `aoMapIntensity` (default 1), live.
function _bindAoIntensity(mat, opts) {
    let v = typeof opts?.aoMapIntensity === 'number' ? opts.aoMapIntensity : 1;
    Object.defineProperty(mat, 'aoMapIntensity', {
        get() { return v; },
        set(x) { v = Number(x); mat._w?.setAoMapIntensity?.(v); _materialChanged(mat); },
        configurable: true, enumerable: true,
    });
    if (v !== 1) mat._w?.setAoMapIntensity?.(v);
}
// A numeric material property three.js has, live: `key` (default `def`) pushed
// through `setter` on change.
function _bindScalar(mat, key, setter, def, opts) {
    let v = typeof opts?.[key] === 'number' ? opts[key] : def;
    Object.defineProperty(mat, key, {
        get() { return v; },
        set(x) { v = Number(x); mat._w?.[setter]?.(v); _materialChanged(mat); },
        configurable: true, enumerable: true,
    });
    if (v !== def) mat._w?.[setter]?.(v);
}
// three.js `envMap`, `combine`, `reflectivity`, `refractionRatio` and
// `envMapRotation` on Basic, Lambert and Phong, live. The rotation is an Euler
// edited in place, so it is pushed before each render when it moved
// (`_syncMaterialTextures`).
function _bindEnvMap(mat, opts) {
    _bindMapSlot(mat, 'envMap', null, 'setEnvMap', opts.envMap);
    _bindScalar(mat, 'combine', 'setCombine', 0, opts);
    _bindScalar(mat, 'reflectivity', 'setReflectivity', 1, opts);
    _bindScalar(mat, 'refractionRatio', 'setRefractionRatio', 0.98, opts);
    const r = opts.envMapRotation;
    mat.envMapRotation = r?.isEuler ? r : new Euler(r?.x ?? 0, r?.y ?? 0, r?.z ?? 0, r?.order ?? 'XYZ');
    _syncEnvRotation(mat);
}
// three.js `envMap`, `envMapIntensity` and `envMapRotation` on Standard and
// Physical: the material's own image-based light, in place of
// `scene.environment`.
function _bindPbrEnvMap(mat, opts) {
    _bindMapSlot(mat, 'envMap', null, 'setEnvMap', opts.envMap);
    _bindScalar(mat, 'envMapIntensity', 'setEnvMapIntensity', 1, opts);
    const r = opts.envMapRotation;
    mat.envMapRotation = r?.isEuler ? r : new Euler(r?.x ?? 0, r?.y ?? 0, r?.z ?? 0, r?.order ?? 'XYZ');
    _syncEnvRotation(mat);
}
function _syncEnvRotation(mat) {
    const e = mat.envMapRotation;
    if (!e || !mat._w?.setEnvMapRotation) return false;
    const last = mat._envRotSynced;
    if (last && last[0] === e.x && last[1] === e.y && last[2] === e.z && last[3] === e.order) return false;
    mat._envRotSynced = [e.x, e.y, e.z, e.order];
    mat._w.setEnvMapRotation(e.x, e.y, e.z, e.order ?? 'XYZ');
    return true;
}
// three.js `lightMap` / `lightMapIntensity`, `bumpMap` / `bumpScale` and
// `specularMap`, live, on the materials that have each.
function _bindLightBumpSpecular(mat, opts, { light = true, bump = true, specular = false } = {}) {
    if (light) {
        _bindMapSlot(mat, 'lightMap', 'setLightMap', 'setLightMapData', opts.lightMap);
        _bindScalar(mat, 'lightMapIntensity', 'setLightMapIntensity', 1, opts);
    }
    if (bump) {
        _bindMapSlot(mat, 'bumpMap', 'setBumpMap', 'setBumpMapData', opts.bumpMap);
        _bindScalar(mat, 'bumpScale', 'setBumpScale', 1, opts);
    }
    if (specular) _bindMapSlot(mat, 'specularMap', 'setSpecularMap', 'setSpecularMapData', opts.specularMap);
}
// The maps three.js's Lambert, Phong and Toon materials take, live, with
// `aoMapIntensity`, `normalScale`, `displacementScale` / `displacementBias`.
function _applyLitMaps(mat, opts = {}) {
    _bindMapSlot(mat, 'map', 'setMap', 'setMapData', opts.map);
    _bindMapSlot(mat, 'emissiveMap', 'setEmissiveMap', 'setEmissiveMapData', opts.emissiveMap);
    _bindMapSlot(mat, 'normalMap', 'setNormalMap', 'setNormalMapData', opts.normalMap);
    _bindMapSlot(mat, 'aoMap', 'setAoMap', 'setAoMapData', opts.aoMap);
    _bindMapSlot(mat, 'displacementMap', 'setDisplacementMap', 'setDisplacementMapData', opts.displacementMap);
    _bindMapSlot(mat, 'alphaMap', 'setAlphaMap', 'setAlphaMapData', opts.alphaMap);
    _bindLightBumpSpecular(mat, opts, { specular: !(mat instanceof MeshToonMaterial) });
    if (!(mat instanceof MeshToonMaterial)) _bindEnvMap(mat, opts);
    _bindAoIntensity(mat, opts);
    const ns = opts.normalScale;
    mat.normalScale = ns?.isVector2 ? ns.clone() : new Vector2(ns?.x ?? 1, ns?.y ?? 1);
    if (mat.normalScale.x !== 1 || mat.normalScale.y !== 1) mat._w?.setNormalScale?.(mat.normalScale.x, mat.normalScale.y);
    mat.displacementScale = opts.displacementScale ?? 1;
    mat.displacementBias = opts.displacementBias ?? 0;
    mat._w?.setDisplacement?.(mat.displacementScale, mat.displacementBias);
}
function _applyStandardExtras(mat, opts) {
    if (!opts || typeof opts !== 'object') return;
    const w = mat._w;
    if (typeof opts.displacementScale === 'number' || typeof opts.displacementBias === 'number') {
        w.setDisplacement?.(opts.displacementScale ?? 1, opts.displacementBias ?? 0);
    }
    const cloudH = typeof opts.cloudHeight === 'number' ? opts.cloudHeight : 0.012;
    const cloudS = typeof opts.cloudShadow === 'number' ? opts.cloudShadow : 0.55;
    const twilight = typeof opts.twilight === 'number' ? opts.twilight : 0.1;
    if (opts.cloudShadowMap || 'twilight' in opts || 'cloudHeight' in opts) {
        w.setAtmosphereShading?.(cloudH, cloudS, 0, twilight);
    }
    if ('twilightColor' in opts && w.setTwilightColor) {
        w.setTwilightColor(_color(opts.twilightColor));
    }

    mat._cloudHeight = cloudH;
    mat._cloudShadow = cloudS;
    mat._cloudRotation = 0;
    mat._twilight = twilight;
    mat._dispScale = opts.displacementScale ?? 0;
    mat._dispBias = opts.displacementBias ?? 0;
    mat._eclipse = null;

    // Live setters so LOD / progressive upgrades (`mat.map = next`) rebind GPU.
    _bindMapSlot(mat, 'map', 'setMap', 'setMapData', opts.map);
    _bindMapSlot(mat, 'normalMap', 'setNormalMap', 'setNormalMapData', opts.normalMap);
    _bindMapSlot(mat, 'roughnessMap', 'setRoughnessMap', 'setRoughnessMapData', opts.roughnessMap);
    _bindMapSlot(mat, 'metalnessMap', 'setMetalnessMap', 'setMetalnessMapData', opts.metalnessMap);
    _bindMapSlot(mat, 'emissiveMap', 'setEmissiveMap', 'setEmissiveMapData', opts.emissiveMap);
    _bindMapSlot(mat, 'aoMap', 'setAoMap', 'setAoMapData', opts.aoMap);
    _bindMapSlot(mat, 'displacementMap', 'setDisplacementMap', 'setDisplacementMapData', opts.displacementMap);
    _bindMapSlot(mat, 'cloudShadowMap', null, 'setCloudShadowMapData', opts.cloudShadowMap);
    _bindMapSlot(mat, 'alphaMap', 'setAlphaMap', 'setAlphaMapData', opts.alphaMap);
    _bindLightBumpSpecular(mat, opts);
    _bindPbrEnvMap(mat, opts);
    _bindAoIntensity(mat, opts);

    Object.defineProperty(mat, 'emissiveIntensity', {
        get() { return mat._emissiveIntensity ?? 1; },
        set(v) {
            mat._emissiveIntensity = Number(v);
            mat._w?.setEmissiveIntensity?.(mat._emissiveIntensity);
        },
        configurable: true, enumerable: true,
    });
    if (typeof opts.emissiveIntensity === 'number') mat.emissiveIntensity = opts.emissiveIntensity;

    Object.defineProperty(mat, 'emissiveNightSide', {
        get() { return mat._emissiveNightSide ?? 0; },
        set(v) {
            mat._emissiveNightSide = Number(v);
            mat._w?.setEmissiveNightSide?.(mat._emissiveNightSide);
        },
        configurable: true, enumerable: true,
    });
    if (typeof opts.emissiveNightSide === 'number') mat.emissiveNightSide = opts.emissiveNightSide;

    Object.defineProperty(mat, 'displacementScale', {
        get() { return mat._dispScale; },
        set(v) {
            mat._dispScale = Number(v);
            mat._w?.setDisplacement?.(mat._dispScale, mat._dispBias);
        },
        configurable: true, enumerable: true,
    });
    Object.defineProperty(mat, 'displacementBias', {
        get() { return mat._dispBias; },
        set(v) {
            mat._dispBias = Number(v);
            mat._w?.setDisplacement?.(mat._dispScale, mat._dispBias);
        },
        configurable: true, enumerable: true,
    });
    Object.defineProperty(mat, 'cloudRotation', {
        get() { return mat._cloudRotation; },
        set(v) {
            mat._cloudRotation = Number(v);
            mat._w?.setAtmosphereShading?.(mat._cloudHeight, mat._cloudShadow, mat._cloudRotation, mat._twilight);
        },
        configurable: true, enumerable: true,
    });
    // Earth demo: `mat.eclipseOccluder = [x,y,z,r]` — sun angular radius ~0.00465 rad.
    Object.defineProperty(mat, 'eclipseOccluder', {
        get() { return mat._eclipse; },
        set(v) {
            mat._eclipse = v;
            if (!mat._w?.setEclipse) return;
            if (!v || !v[3]) mat._w.setEclipse(0, 0, 0, 0, 0.00465);
            else mat._w.setEclipse(v[0], v[1], v[2], v[3], 0.00465);
        },
        configurable: true, enumerable: true,
    });
}

export class MeshStandardMaterial {
    constructor(opts = {}) {
        const c = _matColor(opts);
        const r = (typeof opts === 'object' && opts && 'roughness' in opts) ? opts.roughness : 1.0;
        const m = (typeof opts === 'object' && opts && 'metalness' in opts) ? opts.metalness : 0.0;
        this._w = WebMaterial.standard(c, r, m);
        _applyCommon(this._w, opts); _initMaterialBase(this, opts);
        _applyStandardExtras(this, opts);
        _pbrScalars(this, r, m);
    }
}
export class MeshPhongMaterial { constructor(opts = {}) { this._w = WebMaterial.phong(_matColor(opts)); _applyCommon(this._w, opts); _applyLitMaps(this, opts); _initMaterialBase(this, opts); } }
export class MeshPhysicalMaterial {
    constructor(opts = {}) {
        const o = (typeof opts === 'object' && opts) ? opts : {};
        const p = shimPhysicalOptions(o);
        this._w = WebMaterial.physical(_matColor(opts), p.roughness, p.metalness, p.clearcoat, p.clearcoatRoughness);
        _applyCommon(this._w, opts); _initMaterialBase(this, opts);
        _applyStandardExtras(this, opts);
        _pbrScalars(this, p.roughness, p.metalness);
        _physicalProps(this, o, p);
    }
    /// threers (not three.js): a material from the measured presets of
    /// `materials::presets` — 'gold_foil', 'silver_foil', 'aluminum',
    /// 'brushed_aluminum', 'titanium', 'anodized_titanium', 'solar_cell',
    /// 'array_backing', 'optical_glass', 'white_thermal_paint', 'black_kapton'.
    /// `param` is the preset's one argument where it has one: the streak angle
    /// of 'brushed_aluminum' (radians) and the oxide thickness of
    /// 'anodized_titanium' (nm). `overrides` are ordinary options and win:
    /// `preset('gold_foil', 0, { normalMap: crinkle })`.
    static preset(name, param, overrides = {}) {
        const opts = _wasmMaterialPreset(String(name), param == null ? undefined : Number(param));
        // Linear [r, g, b], the working space: straight into the Color, no decode.
        for (const key of shimPresetColorKeys()) { // glue: marshal
            const [r, g, b] = opts[key];
            const c = new Color();
            c.r = r; c.g = g; c.b = b;
            opts[key] = c;
        }
        return new MeshPhysicalMaterial({ ...opts, ...overrides });
    }
}
// three.js MeshPhysicalMaterial's own properties, live, with three.js's
// defaults. The scalars travel together (`setPhysical`); `sheenColor`,
// `specularColor` and `attenuationColor` are Colors mutated in place, so they
// join the per-render colour sync (`_syncMaterialColors`). `reflectivity` is
// three.js's other view of `ior`.
function _physicalProps(mat, o, v = shimPhysicalOptions(o)) {
    const push = () => {
        const [tmin, tmax] = v.iridescenceThicknessRange;
        mat._w?.setPhysical?.(v.clearcoat, v.clearcoatRoughness, v.ior, v.specularIntensity,
            v.sheen, v.sheenRoughness, v.iridescence, v.iridescenceIOR, tmin, tmax,
            v.anisotropy, v.anisotropyRotation, v.transmission, v.thickness,
            v.attenuationDistance, v.dispersion);
        _materialChanged(mat);
    };
    // `v`: the options over three.js's defaults (`reflectivity` already
    // turned into `ior`), resolved in Rust.
    for (const key of shimPhysicalKeys()) { // glue: marshal
        Object.defineProperty(mat, key, {
            get() { return v[key]; },
            set(x) { v[key] = key === 'iridescenceThicknessRange' ? [...x] : Number(x); push(); },
            configurable: true, enumerable: true,
        });
    }
    Object.defineProperty(mat, 'reflectivity', {
        get() { return shimIorToReflectivity(v.ior); },
        set(r) { mat.ior = shimReflectivityToIor(Number(r)); },
        configurable: true, enumerable: true,
    });
    push();
    // MeshPhysicalMaterial's own maps, live, through the named-slot setters.
    for (const key of shimPhysicalMapKeys()) { // glue: marshal
        _bindMapSlot(mat, key, (w, t) => w.setNamedMap?.(key, t), (w, t) => w.setNamedMapData?.(key, t), o[key]);
    }
    // `clearcoatNormalScale`, a Vector2 edited in place: pushed whenever it
    // has changed, before each render (`_syncMaterialColors`).
    mat.clearcoatNormalScale = o.clearcoatNormalScale?.isVector2 ? o.clearcoatNormalScale.clone()
        : new Vector2(o.clearcoatNormalScale?.x ?? 1, o.clearcoatNormalScale?.y ?? 1);
    (mat._wVec2 ??= []).push({ key: 'clearcoatNormalScale', setter: 'setClearcoatNormalScale', x: NaN, y: NaN });
    const colours = [['sheenColor', 'setSheenColor', 0x000000], ['specularColor', 'setSpecularColor', 0xffffff],
        ['attenuationColor', 'setAttenuationColor', 0xffffff]];
    for (const [key, setter, def] of colours) { // glue: marshal
        mat[key] = new Color(key in o && o[key] != null ? o[key] : def);
        const c = mat[key];
        mat._w?.[setter]?.(new WebColor(c.r, c.g, c.b));
        mat._wColors.push({ key, setter, obj: c, r: c.r, g: c.g, b: c.b });
    }
    // threers's glass modes (not three.js): how a transmissive surface is
    // drawn — 'blend' (three.js's transmission, the default), 'refract'
    // (screen-space refraction), 'glass' (one blended layer) or 'oit'
    // (order-independent; 'glass' where the device cannot). See
    // `docs/materials.md`.
    const initial = shimTransparencyMode(o.transparencyMode);
    let mode = initial === undefined ? 'blend' : o.transparencyMode;
    Object.defineProperty(mat, 'transparencyMode', {
        get() { return mode; },
        set(m) {
            const code = shimTransparencyMode(m);
            if (code === undefined) {
                console.warn(`threers: transparencyMode '${m}' is not one of blend, glass, oit, refract`);
                return;
            }
            mode = m;
            mat._w?.setTransparencyMode?.(code);
            _materialChanged(mat);
        },
        configurable: true, enumerable: true,
    });
    if (mode !== 'blend') mat._w?.setTransparencyMode?.(initial);
}
export class MeshNormalMaterial { constructor(opts = {}) { this._w = WebMaterial.normalMat(); _initMaterialBase(this, opts); } }
export class MeshDepthMaterial { constructor(opts = {}) { this._w = WebMaterial.depth(); _initMaterialBase(this, opts); } }
export class MeshToonMaterial {
    constructor(opts = {}) {
        this._w = WebMaterial.toon(_matColor(opts));
        _applyCommon(this._w, opts);
        _applyLitMaps(this, opts);
        // three.js `gradientMap`: the ramp each light is read through
        // (`getGradientIrradiance`); null is the two-tone default.
        _bindMapSlot(this, 'gradientMap', (w, t) => w.setNamedMap?.('gradientMap', t),
            (w, t) => w.setNamedMapData?.('gradientMap', t), opts.gradientMap);
        _initMaterialBase(this, opts);
        this.isMeshToonMaterial = true;
    }
}
export class LineBasicMaterial {
    constructor(opts = {}) {
        this._w = WebMaterial.line(_matColor(opts));
        // three.js `toneMapped` (every helper passes `false`).
        if (opts?.toneMapped === false) this._w.setToneMapped?.(false);
        // The Material fields three.js has on every material (color,
        // opacity, transparent, depthTest, …).
        _initMaterialBase(this, opts);
    }
}
export class PointsMaterial {
    constructor(opts = {}) {
        opts = (typeof opts === 'object' && opts) ? opts : {};
        this._w = WebMaterial.points(_matColor(opts), opts.size ?? 1);
        this.isPointsMaterial = true;
        _bindScalar(this, 'size', 'setPointSize', 1, opts);
        // three.js's default is `true`; the wasm material's too.
        let attenuate = opts.sizeAttenuation !== false;
        Object.defineProperty(this, 'sizeAttenuation', {
            get() { return attenuate; },
            set(v) { attenuate = v !== false; this._w.setSizeAttenuation(attenuate); _materialChanged(this); },
            configurable: true, enumerable: true,
        });
        if (!attenuate) this._w.setSizeAttenuation(false);
        _bindMapSlot(this, 'map', 'setMap', 'setMapData', opts.map);
        _bindMapSlot(this, 'alphaMap', 'setAlphaMap', 'setAlphaMapData', opts.alphaMap);
        _initMaterialBase(this, opts);
    }
}
export class SpriteMaterial {
    constructor(opts = {}) {
        this._w = WebMaterial.sprite(_matColor(opts));
        _bindMapSlot(this, 'map', 'setMap', 'setMapData', opts.map);
        _bindMapSlot(this, 'alphaMap', 'setAlphaMap', 'setAlphaMapData', opts.alphaMap);
        _applyCommon(this._w, opts); _initMaterialBase(this, opts);
        this.isSpriteMaterial = true;
        this._rotation = 0;
        this._sizeAttenuation = true;
        this.rotation = opts.rotation ?? 0;
        this.sizeAttenuation = opts.sizeAttenuation ?? true;
    }
    /// three.js `rotation`: the quad's turn in the view plane (drawn and hit).
    get rotation() { return this._rotation; }
    set rotation(v) { this._rotation = Number(v) || 0; this._w.setSpriteRotation?.(this._rotation); _materialChanged(this); }
    /// three.js `sizeAttenuation`: false keeps a constant on-screen size.
    get sizeAttenuation() { return this._sizeAttenuation; }
    set sizeAttenuation(v) { this._sizeAttenuation = v !== false; this._w.setSizeAttenuation?.(this._sizeAttenuation); _materialChanged(this); }
}

/** Analytic planetary atmosphere shell — see `WebMaterial.atmosphere`. */
export class AtmosphereMaterial {
    constructor(opts = {}) {
        const o = (typeof opts === 'object' && opts) ? opts : {};
        const a = shimAtmosphereOptions(o);
        this._w = WebMaterial.atmosphere(a.planetRadius, a.atmosphereRadius);
        this.planetRadius = a.planetRadius;
        this.atmosphereRadius = a.atmosphereRadius;
        this._sunset = new Color(o.sunsetColor ?? 0xff7a33);
        this._intensity = a.intensity;
        this._falloff = a.falloff;
        this._opacity = a.opacity;
        this._airglow = a.airglow;
        this._airglowColor = new Color(o.airglowColor ?? 0x4dff8a);
        this._syncAtmosphere();
        this._syncAirglow();
        _initMaterialBase(this, o);
        // setColor does not yet reach Atmosphere in wasm; keep a local tint anyway.
        if ('color' in o) this.color = new Color(o.color);
        const self = this;
        // After _initMaterialBase (it writes plain `opacity`), bind live setters.
        Object.defineProperty(this, 'intensity', {
            get() { return self._intensity; },
            set(v) { self._intensity = Number(v); self._syncAtmosphere(); },
            configurable: true,
            enumerable: true,
        });
        Object.defineProperty(this, 'falloff', {
            get() { return self._falloff; },
            set(v) { self._falloff = Number(v); self._syncAtmosphere(); },
            configurable: true,
            enumerable: true,
        });
        Object.defineProperty(this, 'opacity', {
            get() { return self._opacity; },
            set(v) { self._opacity = Number(v); self._syncAtmosphere(); },
            configurable: true,
            enumerable: true,
        });
        Object.defineProperty(this, 'airglow', {
            get() { return self._airglow; },
            set(v) { self._airglow = Number(v); self._syncAirglow(); },
            configurable: true,
            enumerable: true,
        });
    }
    _syncAtmosphere() {
        this._w.setAtmosphere(_color(this._sunset), this._intensity, this._falloff, this._opacity);
    }
    _syncAirglow() {
        this._w.setAirglow(this._airglow, _color(this._airglowColor));
    }
}

// ---- Scene graph: Object3D and its wasm mirror ----
//
// Every Object3D has one node in a wasm scene graph (a `WebScene`): the graph
// of the Scene it is in, or — for an object outside any Scene — a hidden graph
// it is mirrored into when something needs it there (a raycast, a control).
// The node has the same parent, the same children in the same order, and the
// object's own state: position / quaternion / scale (or `matrix`, with
// `matrixAutoUpdate` off), visibility, layers, render order and shadow flags,
// geometry (groups, draw range, morph attributes, BVH), material or material
// array, morph influences, instance data, skeleton and bind matrices, light
// parameters. The renderer, the raycaster and the controls read only that
// graph, so it is the one scene graph; JS keeps three.js's objects in front of
// it.
//
// Changes reach it through dirty flags. The math types an object owns notify
// it (`position` and `scale` are observed vectors, `rotation` and
// `quaternion` call back through three.js's `_onChange`), and so do the
// accessors three.js leaves plain — `visible`, `layers.mask`, `renderOrder`,
// `castShadow`, `geometry`, `material`, `matrixAutoUpdate`, `children` (add,
// remove, attach) — and a geometry, attribute, material or instance buffer
// tells the objects using it. A dirty object goes on one queue; a sync (before
// a render, a raycast, `scene.updateMatrixWorld()`, or `object._syncNow()`)
// pushes only what is queued, so its wasm calls are O(changed). What three.js
// lets code change with no setter at all — a matrix written with
// `matrixAutoUpdate` off, `morphTargetInfluences`, a light's colour, a
// sprite's `center` — is compared at each sync, for the few objects that have
// such state.

const _D_TRS = 1, _D_VISIBLE = 2, _D_LAYERS = 4, _D_DRAW = 8;
const _D_GEOMETRY = 16, _D_MATERIAL = 32, _D_DATA = 64, _D_CHILDREN = 128;
/// `name` and `uuid`, which animation tracks find nodes by.
const _D_NAME = 256;
const _D_ALL = 511;
/// Objects that have a node and changes not yet pushed to it.
const _mirrorQueue = new Set();
let _object3DId = 1;

/// One wasm scene graph and the JS objects mirrored into it.
class _SceneGraph {
    constructor(w, scene) {
        this.w = w;
        /// The Scene this graph mirrors; null for the hidden graph.
        this.scene = scene;
        this.root = w.rootHandle();
        this.rootId = this.root.id;
        /// node id → WeakRef(object), for hits and control events.
        this.objects = new Map();
        /// What was linked here and the sets each sync walks — objects
        /// compared at each sync, the hidden graph's detached roots, LODs,
        /// removed objects — with the decisions on them (`WebSceneMirror`).
        this.mirror = new WebSceneMirror(this.rootId, scene !== null);
        /// LODs with a node here, whose levels a render may switch.
        this.lods = { add: (lod) => this.mirror.addLod(lod._m.id) };
    }
    /// Hidden graph: ids of the detached roots mirrored under its root.
    get detachedIds() { return this.mirror.detachedIds(); }
    /// The object a node id stands for here, or null.
    objectOf(id) {
        const o = this.objects.get(id)?.deref();
        return o?._m?.graph === this && o._m.id === id ? o : null;
    }
    /// The objects node ids stand for here, skipping the ones gone.
    objectsOf(ids) {
        return Array.from(ids, (id) => this.objectOf(id)).filter(Boolean);
    }
}
let _hiddenGraphInstance = null;
/// The graph objects outside any Scene are mirrored into on demand.
function _hiddenGraph() {
    return _hiddenGraphInstance ??= new _SceneGraph(new WebScene(), null);
}
/// A node goes when its object is collected.
const _nodeFinalizer = typeof FinalizationRegistry === 'function'
    ? new FinalizationRegistry(({ graph, id }) => {
        graph.objects.delete(id);
        graph.mirror.forget(id);
        const h = graph.w.handleOf(id);
        if (h) graph.w.deleteNode(h);
    })
    : null;

/// The top of the JS tree `obj` is in.
function _mirrorRoot(obj) {
    let root = obj;
    for (let p = obj.parent; p; p = p.parent) root = p; // glue: marshal
    return root;
}
function _graphOfRoot(root) {
    return root.isScene === true && root._graph ? root._graph : null;
}
/// The object's node in `graph`, of the kind it needs now — created (or,
/// from another graph, moved there: the node is the object's, whichever
/// graph has it) with its whole state and its subtree when it is not.
function _mirrorEnsure(obj, graph) {
    if (obj._graph === graph) return graph.root;
    const kind = obj._mirrorKind();
    const m = obj._m;
    if (m && m.graph === graph && m.kind === kind) return m.handle;
    const moved = m && m.kind === kind ? _mirrorMove(obj, graph) : null;
    if (!moved && obj._m) _mirrorDrop(obj);
    const handle = moved ?? obj._mirrorCreate(graph.w);
    const rec = { graph, handle, id: handle.id, kind };
    obj._m = rec;
    graph.objects.set(rec.id, obj._wref ??= new WeakRef(obj));
    _nodeFinalizer?.register(obj, { graph, id: rec.id }, rec);
    _mirrorQueue.delete(obj);
    _mirrorPush(obj, _D_ALL | obj._dirtyFlags);
    return handle;
}
/// Move the object's node out of the graph it is in into `graph` (its
/// children follow as they are linked there). Null when it cannot move.
function _mirrorMove(obj, graph) {
    const m = obj._m;
    if (obj.isScene || typeof graph.w.adoptNode !== 'function' || !m.graph.w.hasNode(m.handle)) return null;
    _mirrorForget(m);
    obj._m = null;
    return graph.w.adoptNode(m.graph.w, m.handle) ?? null;
}
/// Objects taken out of their parent since the last sync: the Scene graph
/// their node is in marks it, and drops it at its next sync unless it was put
/// back by then (a move — `add` to another parent, `attach` — goes through
/// `remove`, and should not rebuild a subtree). Without this a removed
/// object's node, and the geometry it holds, stayed in the scene's wasm graph
/// until the object was garbage-collected.
const _mirrorRemoved = { add: (obj) => obj._m?.graph.mirror.markRemoved(obj._m.id) };
function _mirrorDropRemoved(graph) {
    const ids = graph.mirror.removedIds();
    if (!ids.length) return;
    const out = new Float64Array(ids.length);
    for (let i = 0; i < ids.length; i++) out[i] = graph.objectOf(ids[i])?.parent === null;
    for (const d of graph.objectsOf(graph.mirror.dropRemoved(graph.w, out))) { // glue: marshal
        _mirrorForget(d._m);
        d._m = null;
    }
}
/// A node record's object is no longer mirrored by it.
function _mirrorForget(m) {
    _nodeFinalizer?.unregister(m);
    m.graph.objects.delete(m.id);
    m.graph.mirror.forget(m.id);
}
/// Forget the object's node (and delete it from its graph).
function _mirrorDrop(obj) {
    const m = obj._m;
    if (!m || obj.isScene) return;
    _mirrorForget(m);
    if (m.graph.w.hasNode(m.handle)) m.graph.w.deleteNode(m.handle);
    obj._m = null;
}
/// Push the state `flags` name to the object's node.
function _mirrorPush(obj, flags) {
    const m = obj._m;
    const w = m.graph.w, h = m.handle;
    obj._dirtyFlags &= ~flags;
    if (flags & _D_TRS) obj._mirrorTransform(w, h, m);
    // three.js draws nothing for a single material with `visible: false`
    // (TransformControls' drag plane); casts still see it.
    m.graph.mirror.pushState(w, h, flags, obj.visible !== false && obj.material?.visible !== false,
        (obj.layers?.mask ?? 1) >>> 0, Number(obj.renderOrder) || 0, obj.castShadow === true,
        obj.receiveShadow === true, Number(obj.uploadPriority) | 0);
    if (flags & _D_NAME) w.setNameUuid(h, String(obj.name ?? ''), String(obj.uuid ?? ''));
    if (flags & (_D_GEOMETRY | _D_MATERIAL | _D_DATA)) obj._mirrorContent(w, h, flags, m);
    if (flags & _D_CHILDREN) _mirrorChildren(obj, m.graph);
    m.graph.mirror.setPolled(m.id, !!obj._mirrorPolled());
}
/// The node's children: the object's, in order (and any internal ones, such
/// as a BatchedMesh's slots), each mirrored first; the ones linked here anew
/// catch up on what changed while they were elsewhere.
function _mirrorChildren(obj, graph) {
    const m = obj._m;
    const all = [...obj.children, ...(obj._mirrorExtraChildren?.() ?? [])];
    const mirrored = new Uint32Array(all.length);
    for (let i = 0; i < all.length; i++) mirrored[i] = all[i] instanceof Object3D && !all[i].isScene;
    const kids = [];
    for (const i of shimFlagged(mirrored)) kids.push(all[i]);
    for (const c of kids) _mirrorEnsure(c, graph); // glue: marshal
    const ids = new Float64Array(kids.length);
    for (let i = 0; i < kids.length; i++) ids[i] = kids[i]._m.id;
    // Nodes the object built under itself in Rust (a `Candle`'s parts).
    const fresh = graph.mirror.setChildren(graph.w, m.handle, Float64Array.from([...ids, ...(obj._mirrorOwnChildren?.() ?? [])]));
    for (const c of graph.objectsOf(fresh)) _mirrorCatchUp(c, graph); // glue: marshal
    // Anything naming its children by node (an LOD's levels) re-sends them:
    // a child whose kind changed has a new node.
    obj._mirrorAfterChildren?.(graph.w, m.handle, m);
}
/// Push whatever is pending anywhere in `obj`'s subtree (mirrored in `graph`).
function _mirrorCatchUp(obj, graph) {
    const objs = graph.objectsOf(graph.mirror.subtree(obj._m.id));
    const ids = new Float64Array(objs.length), dirty = new Uint32Array(objs.length), polled = new Uint8Array(objs.length);
    for (let i = 0; i < objs.length; i++) {
        ids[i] = objs[i]._m.id;
        dirty[i] = objs[i]._dirtyFlags;
        polled[i] = !!objs[i]._mirrorPolled();
    }
    // The clean ones' polling is recorded in Rust; the dirty ones sync.
    for (const i of graph.mirror.catchUp(ids, dirty, polled)) _mirrorSyncObject(objs[i], graph); // glue: marshal
}
/// Bring one queued object's node up to date in `graph`.
function _mirrorSyncObject(obj, graph) {
    _mirrorQueue.delete(obj);
    if (obj.isScene) {
        if (obj._dirtyFlags) _mirrorPush(obj, obj._dirtyFlags);
        return;
    }
    const m = obj._m;
    if (!m || m.graph !== graph || m.kind !== obj._mirrorKind()) {
        const parent = obj.parent;
        const parentHere = parent && (parent._graph === graph || parent._m?.graph === graph);
        _mirrorEnsure(obj, graph);
        // A new node: re-link it under its parent.
        if (parentHere) _mirrorChildren(parent, graph);
        return;
    }
    if (obj._dirtyFlags) _mirrorPush(obj, obj._dirtyFlags);
}
/// Objects whose per-sync work runs before the queue (helpers recomputing
/// their lines), then the queue, then the compared state.
function _mirrorPreSync(graph) {
    for (const o of graph.objectsOf(graph.mirror.polled())) o._mirrorBeforeSync?.(); // glue: marshal
}
/// Compare the polled objects in the graph's tree (a removed object stops
/// being compared until it is linked again), and push what changed.
function _mirrorPoll(graph) {
    const objs = graph.objectsOf(graph.mirror.pollList());
    const dirty = new Uint32Array(objs.length);
    for (let i = 0; i < objs.length; i++) { // glue: marshal
        objs[i]._mirrorPoll(graph.w, objs[i]._m.handle, objs[i]._m);
        dirty[i] = objs[i]._dirtyFlags;
    }
    for (const i of shimFlagged(dirty)) _mirrorSyncObject(objs[i], graph); // glue: marshal
}
/// Bring a Scene's graph up to date: everything queued for it, then the
/// compared state. Queued objects outside any Scene are left for when they
/// are used (they catch up when linked or cast).
function _mirrorSyncScene(scene) {
    const graph = scene._graph;
    _mirrorDropRemoved(graph);
    _mirrorPreSync(graph);
    const queued = Array.from(_mirrorQueue);
    const where = new Uint32Array(queued.length);
    for (let i = 0; i < queued.length; i++) where[i] = _graphOfRoot(_mirrorRoot(queued[i]))?.mirror.graphId ?? 0;
    for (const i of graph.mirror.queueDrops(where)) _mirrorQueue.delete(queued[i]); // glue: marshal
    for (const i of graph.mirror.queueSyncs(where)) _mirrorSyncQueued(queued[i], graph); // glue: marshal
    _mirrorPoll(graph);
}
/// A queued object, unless an earlier sync took it off the queue.
function _mirrorSyncQueued(obj, graph) {
    if (_mirrorQueue.has(obj)) _mirrorSyncObject(obj, graph);
}
/// Mirror a root that is in no Scene into the hidden graph, up to date.
function _mirrorSyncDetached(root) {
    const graph = _hiddenGraph();
    _mirrorEnsure(root, graph);
    const ids = graph.mirror.addDetached(root._m.id);
    if (ids.length) graph.mirror.keepDetached(graph.w, Float64Array.from(ids, (id) => +(graph.objectOf(id)?.parent === null)));
    _mirrorPreSync(graph);
    _mirrorCatchUp(root, graph);
    _mirrorPoll(graph);
}
/// Bring the graph `obj` is in (its Scene's, or the hidden one) up to date;
/// returns its node record.
function _mirrorSync(obj) {
    const root = _mirrorRoot(obj);
    if (root.isScene === true && root._graph) _mirrorSyncScene(root);
    else _mirrorSyncDetached(root);
    return obj._m;
}
/// Rust picks the level of every auto-updating LOD as it renders (three.js's
/// renderer does it in `projectObject`), so after a draw the levels' JS
/// `visible` is copied back from the graph — code reading it, as in three.js,
/// sees what was drawn.
function _lodReadBack(graph) {
    for (const lod of graph?.objectsOf(graph.mirror.lods()) ?? []) lod._readBackLevels(); // glue: marshal
}
/// What a scene's wasm fog was made from (null: no fog).
function _sceneFogState(f) {
    if (!f) return null;
    const c = f.color;
    return [c?.r ?? 1, c?.g ?? 1, c?.b ?? 1, f.near ?? 1, f.far ?? 1000, f.density ?? 0, f.isFogExp2 ? 1 : 0];
}
/// `a` holds exactly the first `n` numbers of `b` (`===` each).
function _sameNumbers(a, b, n = b.length) {
    return shimSameNumbers(a ?? undefined, b, n);
}

/// Users of a geometry, material or skeleton (WeakRefs to objects), told
/// when it changes.
function _useBy(thing, obj) {
    if (!thing || typeof thing !== 'object') return;
    const users = thing._users ??= new Set();
    users.add(obj._wref ??= new WeakRef(obj));
}
function _notifyUsers(thing, flag, still) {
    // Deleting the entry being visited is safe in a Set's iteration.
    for (const ref of thing?._users ?? []) _notifyUser(thing._users, ref, flag, still); // glue: marshal
}
/// One user: told, or forgotten when it is gone or uses `thing` no more.
function _notifyUser(users, ref, flag, still) {
    const o = ref.deref();
    if (o && still(o)) o._dirty(flag);
    else users.delete(ref);
}
/// A material's wasm state changed (a setter, `needsUpdate`, a rebuilt
/// uniform block): the objects drawn with it pick it up at the next sync.
function _materialChanged(material) {
    _notifyUsers(material, _D_MATERIAL, (o) => o.material === material
        || (Array.isArray(o.material) && o.material.includes(material)));
}
/// Push a material's `color` / `emissive` to its wasm material when user code
/// changed them (in place, or by assigning another Color) since the last push.
/// Called for every drawn material before each render.
function _syncMaterialColors(material) {
    if (!material?._wColors && !material?._wVec2) return;
    const vec2 = material._wVec2 ?? [], colors = material._wColors ?? [];
    // [present, values…] per slot, now and as last pushed; Rust says which changed.
    const vNow = [], vWas = [], cNow = [], cWas = [];
    for (const s of vec2) { // glue: marshal
        const now = material[s.key];
        vNow.push(Number(!!now), now?.x, now?.y);
        vWas.push(1, s.x, s.y);
    }
    for (const s of colors) { // glue: marshal
        cNow.push(..._colorSlotNow(material[s.key], s));
        cWas.push(1, s.r, s.g, s.b, 1);
    }
    const v = shimChangedSlots(Float64Array.from(vWas), Float64Array.from(vNow), 3);
    const c = shimChangedSlots(Float64Array.from(cWas), Float64Array.from(cNow), 5);
    for (const i of v) _pushVec2Slot(material, vec2[i]); // glue: marshal
    for (const i of c) _pushColorSlot(material, colors[i]); // glue: marshal
    if (v.length || c.length) _materialChanged(material);
}
/// A colour slot's [present, r, g, b, same Color object as pushed].
function _colorSlotNow(c, slot) {
    return [+(c?.isColor === true), c?.r, c?.g, c?.b, +(c === slot.obj)];
}
function _pushVec2Slot(material, slot) {
    const v = material[slot.key];
    slot.x = v.x; slot.y = v.y;
    material._w?.[slot.setter]?.(v.x, v.y);
}
function _pushColorSlot(material, slot) {
    const c = material[slot.key];
    slot.obj = c; slot.r = c.r; slot.g = c.g; slot.b = c.b;
    material._w?.[slot.setter]?.(new WebColor(c.r, c.g, c.b));
}

/// The wasm geometry for a JS one: a BufferGeometry's current build, a
/// built-in's (or a loader's) `WebGeometry`; null when there is none to draw.
function _wasmGeometryOf(g) {
    if (!g) return null;
    if (typeof g._wasmGeometry === 'function') return g._wasmGeometry();
    if (g instanceof WebGeometry) return g;
    if (g._w instanceof WebGeometry) return g._w;
    if (g._w instanceof WebBufferGeometry) return g._wShared ??= WebGeometry.shareBufferGeometry(g._w);
    return null;
}
/// What changing a geometry's wasm build is keyed on.
function _geometryKey(g) {
    return g && typeof g._wasmGeometry === 'function' ? `${g._version}:${g._rangeVersion}` : g;
}
let _fallbackMaterialW = null;
/// The wasm material for a JS one (a plain white basic material for none).
function _wasmMaterialOf(material) {
    const w = material?._w;
    if (w instanceof WebMaterial) return w;
    return _fallbackMaterialW ??= WebMaterial.basic(WebColor.fromHex(0xffffff));
}
/// Push a single material or a material array (three.js `mesh.material`).
function _mirrorMaterials(w, h, material, obj, single = obj._wasmMaterialOverride?.()) {
    w.clearNodeMaterials(h);
    if (Array.isArray(material)) {
        if (material.length) w.setNodeMaterial(h, _wasmMaterialOf(material[0]));
        for (const mat of material) { // glue: marshal
            w.pushNodeMaterial(h, _wasmMaterialOf(mat));
            _useBy(mat, obj);
        }
    } else {
        w.setNodeMaterial(h, single ?? _wasmMaterialOf(material));
        _useBy(material, obj);
    }
}

/// Layers with an owner: a changed mask reaches the owner's node.
export class Layers {
    constructor() { this._mask = 1 | 0; this._owner = null; }
    get mask() { return this._mask; }
    /// Stored as given, as three.js (`set` leaves an unsigned mask).
    set mask(v) {
        if (v === this._mask) return;
        this._mask = v;
        this._owner?._dirty(_D_LAYERS);
    }
    set(channel) { this.mask = layersSet(channel); }
    enable(channel) { this.mask = layersEnable(this._mask, channel); }
    enableAll() { this.mask = 0xffffffff | 0; }
    toggle(channel) { this.mask = layersToggle(this._mask, channel); }
    disable(channel) { this.mask = layersDisable(this._mask, channel); }
    disableAll() { this.mask = 0; }
    test(layers) { return layersTest(this._mask, layers.mask); }
    isEnabled(channel) { return layersIsEnabled(this._mask, channel); }
}

/// A Vector3 that tells its owner when it changes (an object's `position`
/// and `scale`).
class _ObservedVector3 extends Vector3 {
    constructor(x, y, z, onChange) {
        super(x, y, z);
        this._onChange = onChange;
    }
    get x() { return this._x; }
    set x(v) { this._x = v; this._onChange?.(); }
    get y() { return this._y; }
    set y(v) { this._y = v; this._onChange?.(); }
    get z() { return this._z; }
    set z(v) { this._z = v; this._onChange?.(); }
    set(x, y, z) {
        if (z === undefined) z = this._z;
        this._x = x; this._y = y; this._z = z;
        this._onChange?.();
        return this;
    }
    copy(v) {
        this._x = v.x; this._y = v.y; this._z = v.z;
        this._onChange?.();
        return this;
    }
    /// A Vector3 kernel's result in slots 0..2: one notification, after the
    /// reads (the owner's callback may run kernels of its own).
    _fromScratch() {
        const s = _shimScratch();
        this._x = s[0]; this._y = s[1]; this._z = s[2];
        this._onChange?.();
        return this;
    }
    toJSON() { return { x: this._x, y: this._y, z: this._z }; }
}

const _o3dV = new Vector3(), _o3dTarget = new Vector3();
const _o3dM = new Matrix4();
const _xAxis = new Vector3(1, 0, 0), _yAxis = new Vector3(0, 1, 0), _zAxis = new Vector3(0, 0, 1);

/// `Object3D.toJSON`'s `serialize`: `element` into `library` once, by uuid.
/// Elements without a `toJSON` of their own are written as their uuid.
function _o3dJsonSerialize(library, element, meta) {
    if (library[element.uuid] === undefined) library[element.uuid] = element.toJSON?.(meta) ?? { uuid: element.uuid };
    return element.uuid;
}

/// `Object3D.toJSON`'s `extractFromCache`: a library's entries, without metadata.
function _o3dJsonExtract(cache) {
    const values = Object.values(cache);
    for (const d of values) Reflect.deleteProperty(d, 'metadata'); // glue: marshal
    return values;
}

/// three.js r165 `Object3D`, mirrored (see above).
export class Object3D {
    constructor() {
        this.isObject3D = true;
        this.id = _object3DId++;
        this.uuid = MathUtils.generateUUID();
        this.name = '';
        this.type = 'Object3D';
        this.parent = null;
        this.children = [];
        this.up = Object3D.DEFAULT_UP.clone();
        this._m = null;
        this._dirtyFlags = 0;
        const changed = () => this._dirty(_D_TRS);
        const rotation = new Euler();
        const quaternion = new Quaternion();
        rotation._onChange(() => { quaternion.setFromEuler(rotation, false); changed(); });
        quaternion._onChange(() => { rotation.setFromQuaternion(quaternion, undefined, false); changed(); });
        this._position = new _ObservedVector3(0, 0, 0, changed);
        this._rotation = rotation;
        this._quaternion = quaternion;
        this._scale = new _ObservedVector3(1, 1, 1, changed);
        this.modelViewMatrix = new Matrix4();
        this.normalMatrix = new Matrix3();
        this.matrix = new Matrix4();
        this.matrixWorld = new Matrix4();
        this._matrixAutoUpdate = Object3D.DEFAULT_MATRIX_AUTO_UPDATE;
        this.matrixWorldAutoUpdate = Object3D.DEFAULT_MATRIX_WORLD_AUTO_UPDATE;
        this.matrixWorldNeedsUpdate = false;
        this._layers = new Layers();
        this._layers._owner = this;
        this._visible = true;
        this._castShadow = false;
        this._receiveShadow = false;
        this.frustumCulled = true;
        this._renderOrder = 0;
        this.animations = [];
        this.userData = {};
    }

    // three.js makes these four non-writable; assigning copies instead.
    get position() { return this._position; }
    set position(v) { this._position.copy(v); }
    get rotation() { return this._rotation; }
    set rotation(v) { this._rotation.copy(v); }
    get quaternion() { return this._quaternion; }
    set quaternion(v) { this._quaternion.copy(v); }
    get scale() { return this._scale; }
    set scale(v) { this._scale.copy(v); }
    get layers() { return this._layers; }
    set layers(v) { this._layers.mask = v?.mask ?? 1; }
    get name() { return this._name; }
    set name(v) { if (v !== this._name) { this._name = v; this._dirty(_D_NAME); } }
    get uuid() { return this._uuid; }
    set uuid(v) { if (v !== this._uuid) { this._uuid = v; this._dirty(_D_NAME); } }
    get visible() { return this._visible; }
    set visible(v) { v = !!v; if (v !== this._visible) { this._visible = v; this._dirty(_D_VISIBLE); } }
    get castShadow() { return this._castShadow; }
    set castShadow(v) { v = !!v; if (v !== this._castShadow) { this._castShadow = v; this._dirty(_D_DRAW); } }
    get receiveShadow() { return this._receiveShadow; }
    set receiveShadow(v) { v = !!v; if (v !== this._receiveShadow) { this._receiveShadow = v; this._dirty(_D_DRAW); } }
    get renderOrder() { return this._renderOrder; }
    set renderOrder(v) { if (v !== this._renderOrder) { this._renderOrder = v; this._dirty(_D_DRAW); } }
    /// threers extension: under `renderer.uploadBudget`, which new meshes are
    /// uploaded first. Higher first, then those in view, then scene order.
    /// Default 0. It orders first uploads only; drawing is unaffected.
    get uploadPriority() { return this._uploadPriority ?? 0; }
    set uploadPriority(v) { if (v !== this._uploadPriority) { this._uploadPriority = v; this._dirty(_D_DRAW); } }
    get matrixAutoUpdate() { return this._matrixAutoUpdate; }
    set matrixAutoUpdate(v) { v = !!v; if (v !== this._matrixAutoUpdate) { this._matrixAutoUpdate = v; this._dirty(_D_TRS); } }
    /// The object's node handle in its wasm graph — mirrored (with its graph
    /// brought up to date) when asked for, so code that addresses nodes by id
    /// (post-processing selections) sees every object it is given.
    get _handle() {
        if (!this._m || this._dirtyFlags) _mirrorSync(this);
        return this._m?.handle ?? null;
    }
    set _handle(_v) { /* the mirror owns it */ }

    /// Mark state for the next sync (see the section notes).
    _dirty(flags) {
        this._dirtyFlags |= flags;
        if (this._m) _mirrorQueue.add(this);
    }
    /// Push this object's graph (its Scene's, or the hidden one) to wasm now.
    _syncNow() { _mirrorSync(this); return this; }

    // ---- mirror hooks, overridden per kind ----
    /// What node this object needs; a change re-creates it.
    _mirrorKind() { return this.isGroup === true ? 'group:g' : 'group'; }
    _mirrorCreate(w) { return w.createGroup(this.isGroup === true); }
    _mirrorTransform(w, h, m) {
        if (this._matrixAutoUpdate) {
            const p = this._position, q = this._quaternion, s = this._scale;
            w.setTRS(h, p.x, p.y, p.z, q._x, q._y, q._z, q._w, s.x, s.y, s.z);
            m.matrix = null;
        } else {
            const e = this.matrix.elements;
            w.setLocalMatrix(h, Float32Array.from(e));
            m.matrix = Float64Array.from(e);
        }
    }
    _mirrorContent(_w, _h, _flags, _m) {}
    /// Whether the object has state compared at each sync.
    _mirrorPolled() { return !this._matrixAutoUpdate; }
    _mirrorPoll(_w, _h, m) {
        if (!this._matrixAutoUpdate && !_sameNumbers(m.matrix, this.matrix.elements, 16)) this._dirty(_D_TRS);
    }

    onBeforeShadow() {}
    onAfterShadow() {}
    onBeforeRender() {}
    onAfterRender() {}

    /// The matrix and TRS into scratch slots 0, 16, 19, 23 (`object3dApplyMatrix4`).
    _putTRS(s) {
        _elementsPut(s, 0, this.matrix.elements, 16);
        _v3Put(s, 16, this._position);
        _v4Put(s, 19, this._quaternion);
        _v3Put(s, 23, this._scale);
    }
    /// `object3dApplyMatrix4` / `object3dAttach`'s result onto the object.
    _applied(s) {
        if (this.matrixAutoUpdate) this.matrixWorldNeedsUpdate = true;
        _elementsTake(s, this.matrix.elements, 16);
        // Every read before any write: the quaternion's change runs a kernel.
        const px = s[16], py = s[17], pz = s[18];
        const qx = s[19], qy = s[20], qz = s[21], qw = s[22];
        const sx = s[23], sy = s[24], sz = s[25];
        this._position.set(px, py, pz);
        this._quaternion.set(qx, qy, qz, qw);
        this._scale.set(sx, sy, sz);
        if (!this.matrixAutoUpdate) this._dirty(_D_TRS);
        return this;
    }
    applyMatrix4(matrix) {
        const s = _shimScratch();
        this._putTRS(s);
        _elementsPut(s, 26, matrix.elements, 16);
        object3dApplyMatrix4(this.matrixAutoUpdate);
        return this._applied(s);
    }
    applyQuaternion(q) {
        const s = _shimScratch();
        _v4Put(s, 0, this._quaternion);
        _v4Put(s, 4, q);
        object3dApplyQuaternion();
        this._quaternion._fromScratch();
        return this;
    }
    setRotationFromAxisAngle(axis, angle) { this.quaternion.setFromAxisAngle(axis, angle); }
    setRotationFromEuler(euler) { this.quaternion.setFromEuler(euler, true); }
    setRotationFromMatrix(m) { this.quaternion.setFromRotationMatrix(m); }
    setRotationFromQuaternion(q) { this.quaternion.copy(q); }
    rotateOnAxis(axis, angle) {
        const s = _shimScratch();
        _v4Put(s, 0, this._quaternion);
        _v3Put(s, 4, axis);
        object3dRotateOnAxis(angle);
        this._quaternion._fromScratch();
        return this;
    }
    rotateOnWorldAxis(axis, angle) {
        const s = _shimScratch();
        _v4Put(s, 0, this._quaternion);
        _v3Put(s, 4, axis);
        object3dRotateOnWorldAxis(angle);
        this._quaternion._fromScratch();
        return this;
    }
    rotateX(angle) { return this.rotateOnAxis(_xAxis, angle); }
    rotateY(angle) { return this.rotateOnAxis(_yAxis, angle); }
    rotateZ(angle) { return this.rotateOnAxis(_zAxis, angle); }
    translateOnAxis(axis, distance) {
        const s = _shimScratch();
        _v3Put(s, 0, this._position);
        _v4Put(s, 3, this._quaternion);
        _v3Put(s, 7, axis);
        object3dTranslateOnAxis(distance);
        this._position._fromScratch();
        return this;
    }
    translateX(distance) { return this.translateOnAxis(_xAxis, distance); }
    translateY(distance) { return this.translateOnAxis(_yAxis, distance); }
    translateZ(distance) { return this.translateOnAxis(_zAxis, distance); }
    localToWorld(vector) {
        this.updateWorldMatrix(true, false);
        const s = _shimScratch();
        _v3Put(s, 0, vector);
        _elementsPut(s, 3, this.matrixWorld.elements, 16);
        object3dLocalToWorld();
        return vector._fromScratch();
    }
    worldToLocal(vector) {
        this.updateWorldMatrix(true, false);
        const s = _shimScratch();
        _v3Put(s, 0, vector);
        _elementsPut(s, 3, this.matrixWorld.elements, 16);
        object3dWorldToLocal();
        return vector._fromScratch();
    }
    /// three.js `lookAt`: cameras and lights turn -Z to the target, the rest +Z;
    /// a parent's rotation is divided out.
    lookAt(x, y, z) {
        if (x?.isVector3 || (x && typeof x === 'object')) _o3dTarget.copy(x);
        else _o3dTarget.set(x, y, z);
        const parent = this.parent;
        this.updateWorldMatrix(true, false);
        const s = _shimScratch();
        _elementsPut(s, 0, this.matrixWorld.elements, 16);
        _v3Put(s, 16, _o3dTarget);
        _v3Put(s, 19, this.up);
        if (parent) _elementsPut(s, 22, parent.matrixWorld.elements, 16);
        object3dLookAt(this.isCamera === true || this.isLight === true, !!parent);
        this._quaternion._fromScratch();
        if (this._lookAt) this._lookAt.copy(_o3dTarget);
    }
    add(object) {
        if (arguments.length > 1) {
            for (let i = 0; i < arguments.length; i++) this.add(arguments[i]);
            return this;
        }
        if (Array.isArray(object)) { for (const o of object) this.add(o); return this; }
        if (object === this) {
            console.error('THREE.Object3D.add: object can\'t be added as a child of itself.', object);
            return this;
        }
        if (object && typeof object === 'object') {
            object.removeFromParent?.();
            if (object.parent) object.parent.remove?.(object);
            object.parent = this;
            this.children.push(object);
            this._dirty(_D_CHILDREN);
            object.dispatchEvent?.({ type: 'added' });
            this.dispatchEvent?.({ type: 'childadded', child: object });
        } else {
            console.error('THREE.Object3D.add: object not an instance of THREE.Object3D.', object);
        }
        return this;
    }
    remove(object) {
        if (arguments.length > 1) {
            for (let i = 0; i < arguments.length; i++) this.remove(arguments[i]);
            return this;
        }
        if (Array.isArray(object)) { for (const o of object) this.remove(o); return this; }
        const index = this.children.indexOf(object);
        if (index !== -1) {
            object.parent = null;
            this.children.splice(index, 1);
            this._dirty(_D_CHILDREN);
            if (object._m) _mirrorRemoved.add(object);
            object.dispatchEvent?.({ type: 'removed' });
            this.dispatchEvent?.({ type: 'childremoved', child: object });
        }
        return this;
    }
    removeFromParent() {
        const parent = this.parent;
        if (parent !== null) parent.remove(this);
        return this;
    }
    clear() { return this.remove(...this.children); }
    /// three.js `attach`: re-parent keeping the world transform.
    attach(object) {
        this.updateWorldMatrix(true, false);
        const old = object.parent;
        if (old !== null) old.updateWorldMatrix(true, false);
        const s = _shimScratch();
        object._putTRS(s);
        _elementsPut(s, 26, this.matrixWorld.elements, 16);
        if (old !== null) _elementsPut(s, 42, old.matrixWorld.elements, 16);
        object3dAttach(old !== null, object.matrixAutoUpdate);
        object._applied(s);
        object.removeFromParent();
        object.parent = this;
        this.children.push(object);
        this._dirty(_D_CHILDREN);
        object.updateWorldMatrix(false, true);
        object.dispatchEvent?.({ type: 'added' });
        this.dispatchEvent?.({ type: 'childadded', child: object });
        return this;
    }
    getObjectById(id) { return this.getObjectByProperty('id', id); }
    getObjectByName(name) { return this.getObjectByProperty('name', name); }
    getObjectByProperty(name, value) {
        if (this[name] === value) return this;
        for (const c of this.children) {
            const found = c.getObjectByProperty?.(name, value);
            if (found !== undefined) return found;
        }
        return undefined;
    }
    getObjectsByProperty(name, value, result = []) {
        if (this[name] === value) result.push(this);
        for (const c of this.children) c.getObjectsByProperty?.(name, value, result);
        return result;
    }
    getWorldPosition(target = new Vector3()) {
        this.updateWorldMatrix(true, false);
        return target.setFromMatrixPosition(this.matrixWorld);
    }
    getWorldQuaternion(target = new Quaternion()) {
        this.updateWorldMatrix(true, false);
        _elementsPut(_shimScratch(), 0, this.matrixWorld.elements, 16);
        object3dWorldQuaternion();
        return target._fromScratch();
    }
    getWorldScale(target = new Vector3()) {
        this.updateWorldMatrix(true, false);
        _elementsPut(_shimScratch(), 0, this.matrixWorld.elements, 16);
        object3dWorldScale();
        return target._fromScratch();
    }
    getWorldDirection(target = new Vector3()) {
        this.updateWorldMatrix(true, false);
        _elementsPut(_shimScratch(), 0, this.matrixWorld.elements, 16);
        object3dWorldDirection();
        return target._fromScratch();
    }
    /// The base kind has nothing to hit; Mesh, Line, Points and Sprite cast in
    /// Rust, and an object's own `raycast` (three.js lets code replace it) is
    /// called as three.js calls it.
    raycast() {}
    traverse(callback) {
        callback(this);
        for (const c of this.children) c.traverse?.(callback);
    }
    traverseVisible(callback) {
        if (this.visible === false) return;
        callback(this);
        for (const c of this.children) c.traverseVisible?.(callback);
    }
    traverseAncestors(callback) {
        const parent = this.parent;
        if (parent !== null) { callback(parent); parent.traverseAncestors(callback); }
    }
    updateMatrix() {
        this.matrix.compose(this.position, this.quaternion, this.scale);
        this.matrixWorldNeedsUpdate = true;
    }
    /// three.js `updateMatrixWorld`, the whole subtree in one Rust call.
    updateMatrixWorld(force) { _o3dWorldPass(this, 0, !!force, [], true); }
    /// three.js `updateWorldMatrix`, the ancestors and subtree in one Rust call.
    updateWorldMatrix(updateParents, updateChildren) {
        _o3dWorldPass(this, 1, false, updateParents === true ? _o3dWorldChain(this) : [], updateChildren === true);
    }
    /// three.js r165 `toJSON`. Which keys of `object` are written (defaults
    /// left out) and which library sections the root keeps are decided in
    /// Rust (src/three_shim/object3d/json.rs); this gathers the facts and
    /// copies the values named.
    toJSON(meta) {
        // `meta` is a string when called from JSON.stringify.
        const root = meta === undefined || typeof meta === 'string';
        const output = {};
        if (root) {
            meta = {};
            for (const k of object3dJsonLibraries()) meta[k] = {}; // glue: marshal
            const [version, generator] = object3dJsonMetadata();
            output.metadata = { version, type: 'Object', generator };
        }
        const bg = this.background, env = this.environment;
        const facts = [
            this.name === '', this.castShadow === true, this.receiveShadow === true, this.visible !== false,
            this.frustumCulled !== false, this.renderOrder, Object.keys(this.userData ?? {}).length,
            this.matrixAutoUpdate !== false, this.isInstancedMesh === true, this.instanceColor != null,
            this.isScene === true, bg?.isColor === true, bg?.isTexture === true, env?.isTexture === true,
            env?.isRenderTargetTexture === true, this.isMesh === true || this.isLine === true || this.isPoints === true,
            this.isSkinnedMesh === true, this.skeleton !== undefined, this.material !== undefined,
            this.children.length, this.animations?.length ?? 0,
        ];
        const value = {
            uuid: () => this.uuid, type: () => this.type, name: () => this.name,
            castShadow: () => this.castShadow, receiveShadow: () => this.receiveShadow, visible: () => this.visible,
            frustumCulled: () => this.frustumCulled, renderOrder: () => this.renderOrder, userData: () => this.userData,
            layers: () => this.layers.mask, matrix: () => this.matrix.toArray(), up: () => this.up.toArray(),
            matrixAutoUpdate: () => this.matrixAutoUpdate,
            count: () => this.count, instanceMatrix: () => this.instanceMatrix.toJSON(), instanceColor: () => this.instanceColor.toJSON(),
            background: () => (bg.isColor ? bg.toJSON() : bg.toJSON(meta).uuid), environment: () => env.toJSON(meta).uuid,
            geometry: () => _o3dJsonSerialize(meta.geometries, this.geometry, meta),
            bindMode: () => this.bindMode, bindMatrix: () => this.bindMatrix.toArray(),
            skeleton: () => _o3dJsonSerialize(meta.skeletons, this.skeleton, meta),
            material: () => (Array.isArray(this.material)
                ? this.material.map((m) => _o3dJsonSerialize(meta.materials, m, meta)) // glue: marshal
                : _o3dJsonSerialize(meta.materials, this.material, meta)),
            children: () => this.children.map((c) => c.toJSON(meta).object), // glue: marshal
            animations: () => this.animations.map((a) => _o3dJsonSerialize(meta.animations, a, meta)), // glue: marshal
        };
        const object = {};
        for (const k of object3dJsonKeys(facts)) object[k] = value[k](); // glue: marshal
        if (root) {
            const counts = object3dJsonLibraries().map((k) => Object.keys(meta[k]).length); // glue: marshal
            for (const k of object3dJsonLibraryKeys(counts)) output[k] = _o3dJsonExtract(meta[k]); // glue: marshal
        }
        output.object = object;
        return output;
    }
    clone(recursive) { return new this.constructor().copy(this, recursive); }
    copy(source, recursive = true) {
        this.name = source.name;
        this.up.copy(source.up);
        this.position.copy(source.position);
        this.rotation.order = source.rotation.order;
        this.quaternion.copy(source.quaternion);
        this.scale.copy(source.scale);
        this.matrix.copy(source.matrix);
        this.matrixWorld.copy(source.matrixWorld);
        this.matrixAutoUpdate = source.matrixAutoUpdate;
        this.matrixWorldAutoUpdate = source.matrixWorldAutoUpdate;
        this.matrixWorldNeedsUpdate = source.matrixWorldNeedsUpdate;
        this.layers.mask = source.layers.mask;
        this.visible = source.visible;
        this.castShadow = source.castShadow;
        this.receiveShadow = source.receiveShadow;
        this.frustumCulled = source.frustumCulled;
        this.renderOrder = source.renderOrder;
        if (source._uploadPriority !== undefined) this.uploadPriority = source._uploadPriority;
        this.animations = source.animations.slice();
        this.userData = JSON.parse(JSON.stringify(source.userData ?? {}));
        if (recursive === true) {
            for (const child of source.children) this.add(child.clone());
        }
        return this;
    }
}
Object3D.DEFAULT_UP = new Vector3(0, 1, 0);
Object3D.DEFAULT_MATRIX_AUTO_UPDATE = true;
Object3D.DEFAULT_MATRIX_WORLD_AUTO_UPDATE = true;
const _o3dUpdateMatrixWorld = Object3D.prototype.updateMatrixWorld;
const _o3dUpdateWorldMatrix = Object3D.prototype.updateWorldMatrix;

// `update_world_matrices`'s layout (src/three_shim/object3d.rs): a header,
// then per node its parent's index, flags, TRS, matrix and matrixWorld, then
// the calls (node, force) the pass leaves to the glue.
const _O3D_HEADER = 20, _O3D_STRIDE = 44, _O3D_MATRIX = 12, _O3D_WORLD = 28;
let _o3dWorldView = null, _o3dWorldNodes = 0;
/// `object3dWorldChildStarts` for modes 0 and 1, taken at the first pass.
let _o3dChildStarts = null;

/// A node's flags for the pass: 1 matrixAutoUpdate, 2 matrixWorldAutoUpdate,
/// 4 matrixWorldNeedsUpdate, 64 / 128 its own updateMatrixWorld / updateWorldMatrix.
function _o3dFlags(x) {
    return (x.matrixAutoUpdate ? 1 : 0) | (x.matrixWorldAutoUpdate === true ? 2 : 0)
        | (x.matrixWorldNeedsUpdate === true ? 4 : 0) | (x.updateMatrixWorld !== _o3dUpdateMatrixWorld ? 64 : 0)
        | (x.updateWorldMatrix !== _o3dUpdateWorldMatrix ? 128 : 0);
}
/// A `Float64Array` over the wasm buffer the pass runs on, with room for `n`
/// nodes at least (Rust sizes it), taken again when the buffer or memory grew.
function _o3dWorldBuf(n) {
    if (_o3dWorldView === null || _o3dWorldView.byteLength === 0 || _o3dWorldNodes < n) {
        const ptr = object3dWorldBuffer(n);
        _o3dWorldNodes = object3dWorldCapacity();
        _o3dWorldView = new Float64Array(shimMemory().buffer, ptr, object3dWorldLength());
    }
    return _o3dWorldView;
}

/// The ancestors `updateWorldMatrix(true, …)` computes above `node`, topmost
/// first. Rust decides where the walk up stops; an ancestor with its own
/// `updateWorldMatrix` that stops it is called here, before the pass.
function _o3dWorldChain(node) {
    const up = [];
    for (let p = node.parent; p != null; p = p.parent) up.push(p);
    const buf = _o3dWorldBuf(up.length);
    for (let i = 0; i < up.length; i++) {
        buf[i] = (up[i].matrixWorldAutoUpdate === true ? 2 : 0) | (up[i].updateWorldMatrix !== _o3dUpdateWorldMatrix ? 128 : 0);
    }
    object3dWorldAncestors(up.length);
    const keep = buf[0];
    up[buf[1]]?.updateWorldMatrix?.(true, false);
    up.length = keep;
    return up.reverse();
}

/// `updateMatrixWorld(force)` (mode 0) or `updateWorldMatrix(…, children)`
/// (mode 1) from `root` under its ancestors `chain` (topmost first): the
/// chain, the root and, with `children`, its subtree sent with each node's
/// flags, every matrix computed in one Rust call, the results copied back.
/// Rust decides which nodes the call reaches; one with its own update method
/// (a Camera, a SkinnedMesh) it lists with the force three.js would pass it,
/// and the glue calls it after the pass. Below such a node nothing is sent:
/// its own method walks its subtree.
function _o3dWorldPass(root, mode, force, chain, children) {
    const nodes = chain, parents = [], flags = [];
    const outer = (nodes.length > 0 ? nodes[0] : root).parent, first = nodes.length;
    nodes.push(root);
    for (let i = 0; i < nodes.length; i++) {
        parents.push(-1);
        flags.push(_o3dFlags(nodes[i]));
    }
    // The root's children, then each node's unless Rust's table says the
    // node walks its own subtree (it starts the loop past the end).
    const from = (_o3dChildStarts ??= [object3dWorldChildStarts(0), object3dWorldChildStarts(1)])[mode];
    for (const c of children ? root.children : []) {
        nodes.push(c);
        parents.push(first);
    }
    for (let i = first + 1; i < nodes.length; i++) { // glue: marshal
        flags.push(_o3dFlags(nodes[i]));
        for (let k = from[flags[i]], kids = nodes[i].children; k < kids.length; k++) { // glue: marshal
            nodes.push(kids[k]);
            parents.push(i);
        }
    }
    const n = nodes.length, buf = _o3dWorldBuf(n), pw = outer?.matrixWorld;
    buf[0] = mode;
    buf[1] = force ? 1 : 0;
    buf[2] = pw ? 1 : 0;
    buf[3] = first;
    if (pw) _elementsPut(buf, 4, pw.elements, 16);
    for (let i = 0, o = _O3D_HEADER; i < n; i++, o += _O3D_STRIDE) {
        const x = nodes[i];
        buf[o] = parents[i];
        buf[o + 1] = flags[i];
        buf[o + 2] = x._position._x; buf[o + 3] = x._position._y; buf[o + 4] = x._position._z;
        buf[o + 5] = x._quaternion._x; buf[o + 6] = x._quaternion._y; buf[o + 7] = x._quaternion._z; buf[o + 8] = x._quaternion._w;
        buf[o + 9] = x._scale._x; buf[o + 10] = x._scale._y; buf[o + 11] = x._scale._z;
    }
    for (let i = 0, m = _O3D_HEADER + _O3D_MATRIX, w = _O3D_HEADER + _O3D_WORLD; i < n; i++, m += _O3D_STRIDE, w += _O3D_STRIDE) { // glue: marshal
        _elementsPut(buf, m, nodes[i].matrix.elements, nodes[i].matrixAutoUpdate ? 0 : 16);
        _elementsPut(buf, w, nodes[i].matrixWorld.elements, 16);
    }
    const called = object3dUpdateWorldMatrices(n);
    // flags out: 4 matrixWorldNeedsUpdate, 16 matrixWorld written, 32
    // visited, 256 matrix written.
    for (let i = 0, f = _O3D_HEADER + 1, m = _O3D_HEADER + _O3D_MATRIX, w = _O3D_HEADER + _O3D_WORLD; i < n; i++, f += _O3D_STRIDE, m += _O3D_STRIDE, w += _O3D_STRIDE) { // glue: marshal
        _elementsGet(buf, m, nodes[i].matrix.elements, buf[f] & 256 ? 16 : 0);
        _elementsGet(buf, w, nodes[i].matrixWorld.elements, buf[f] & 16 ? 16 : 0);
        nodes[i].matrixWorldNeedsUpdate = buf[f] & 32 ? (buf[f] & 4) !== 0 : nodes[i].matrixWorldNeedsUpdate;
    }
    if (called === 0) return;
    // Read before the calls: they run passes of their own over the buffer.
    const objs = [], forces = [];
    for (let k = 0, o = _O3D_HEADER + n * _O3D_STRIDE; k < called; k++, o += 2) {
        objs.push(nodes[buf[o]]);
        forces.push(buf[o + 1] !== 0);
    }
    if (mode === 0) for (let k = 0; k < objs.length; k++) objs[k].updateMatrixWorld?.(forces[k]); // glue: marshal
    else for (let k = 0; k < objs.length; k++) objs[k].updateWorldMatrix?.(false, true); // glue: marshal
}

/// `n` values from slot `at` of `s` into `e`.
function _elementsGet(s, at, e, n) {
    for (let i = 0; i < n; i++) e[i] = s[at + i];
}

/// three.js `Group`.
export class Group extends Object3D {
    constructor() {
        super();
        this.isGroup = true;
        this.type = 'Group';
    }
}

/// three.js `Bone`: a joint in a skeleton's hierarchy.
export class Bone extends Object3D {
    constructor() {
        super();
        this.isBone = true;
        this.type = 'Bone';
    }
}

/// The mesh-kinds' shared mirror: geometry, material(s), morph influences.
function _mirrorMeshContent(obj, w, h, flags, m) {
    if (flags & _D_GEOMETRY) {
        const key = _geometryKey(obj.geometry);
        const g = _wasmGeometryOf(obj.geometry);
        if (g && m.geometry !== key) {
            w.setNodeGeometry(h, g, undefined);
            m.geometry = key;
        }
        _useBy(obj.geometry, obj);
        // three.js reads `morphTargetInfluences` per draw; the geometry may have
        // brought (or dropped) targets.
        flags |= _D_DATA;
    }
    if (flags & _D_MATERIAL) _mirrorMaterials(w, h, obj.material, obj);
    if (flags & _D_DATA) {
        const inf = obj.morphTargetInfluences ?? [];
        const has = m.graph.mirror.pushMorph(w, h, Float32Array.from(inf), !!m.morph);
        m.morph = has ? Float64Array.from(inf) : null;
    }
}

/// three.js r165 `Mesh`.
export class Mesh extends Object3D {
    constructor(geometry = new BufferGeometry(), material = new MeshBasicMaterial()) {
        super();
        this.isMesh = true;
        this.type = 'Mesh';
        this._geometry = geometry;
        this._material = material;
        this.morphTargetDictionary = undefined;
        this.morphTargetInfluences = undefined;
        this.updateMorphTargets();
    }
    get geometry() { return this._geometry; }
    set geometry(g) { if (g !== this._geometry) { this._geometry = g; this._dirty(_D_GEOMETRY); } }
    get material() { return this._material; }
    set material(m) { this._material = m; this._dirty(_D_MATERIAL); }
    /// three.js: sized from the geometry's first morph attribute, named from
    /// its targets.
    updateMorphTargets() {
        const morphAttributes = this.geometry?.morphAttributes;
        const keys = morphAttributes ? Object.keys(morphAttributes) : [];
        if (keys.length > 0) {
            const morphAttribute = morphAttributes[keys[0]];
            if (morphAttribute !== undefined) {
                this.morphTargetInfluences = new Array(morphAttribute.length).fill(0);
                this.morphTargetDictionary = {};
                for (const [m, a] of morphAttribute.entries()) this.morphTargetDictionary[a.name || String(m)] = m;
            }
        }
        this._dirty(_D_DATA);
    }
    copy(source, recursive) {
        super.copy(source, recursive);
        if (source.morphTargetInfluences !== undefined) this.morphTargetInfluences = source.morphTargetInfluences.slice();
        if (source.morphTargetDictionary !== undefined) this.morphTargetDictionary = Object.assign({}, source.morphTargetDictionary);
        this.material = Array.isArray(source.material) ? source.material.slice() : source.material;
        this.geometry = source.geometry;
        return this;
    }
    raycast(raycaster, intersects) { _rcCast(raycaster, this, intersects); }
    _mirrorKind() { return _wasmGeometryOf(this.geometry) ? 'mesh' : 'group'; }
    _mirrorCreate(w) {
        const g = _wasmGeometryOf(this.geometry);
        if (!g) return w.createGroup(false);
        const mat = Array.isArray(this.material) ? this.material[0] : this.material;
        return w.createMesh(g, this._wasmMaterialOverride?.() ?? _wasmMaterialOf(mat));
    }
    _mirrorContent(w, h, flags, m) {
        if (m.kind === 'group') return;
        _mirrorMeshContent(this, w, h, flags, m);
    }
    _mirrorPolled() { return super._mirrorPolled() || this.morphTargetInfluences?.length > 0; }
    _mirrorPoll(w, h, m) {
        super._mirrorPoll(w, h, m);
        const inf = this.morphTargetInfluences;
        if (inf?.length && !_sameNumbers(m.morph, inf)) this._dirty(_D_DATA);
    }
}

/// three.js `Sprite`: a camera-facing quad.
export class Sprite extends Object3D {
    constructor(material = new SpriteMaterial()) {
        super();
        this.isSprite = true;
        this.type = 'Sprite';
        this._material = material;
        this.center = new Vector2(0.5, 0.5);
    }
    get material() { return this._material; }
    set material(m) { this._material = m; this._dirty(_D_MATERIAL); }
    /// three.js needs `raycaster.camera` (set by `setFromCamera`) for sprites.
    raycast(raycaster, intersects) {
        if (raycaster.camera === null || raycaster.camera === undefined) {
            console.error('THREE.Sprite: "Raycaster.camera" needs to be set in order to raycast against sprites.');
            return;
        }
        _rcCast(raycaster, this, intersects);
    }
    copy(source, recursive) {
        super.copy(source, recursive);
        if (source.center !== undefined) this.center.copy(source.center);
        this.material = source.material;
        return this;
    }
    _mirrorKind() { return 'sprite'; }
    _mirrorCreate(w) { return w.createSprite(_wasmMaterialOf(this.material)); }
    _mirrorContent(w, h, flags, m) {
        if (flags & _D_MATERIAL) _mirrorMaterials(w, h, this.material, this);
        if (flags & _D_DATA) {
            w.setSpriteCenter(h, this.center.x, this.center.y);
            m.center = [this.center.x, this.center.y];
        }
    }
    _mirrorPolled() { return true; }
    _mirrorPoll(w, h, m) {
        super._mirrorPoll(w, h, m);
        if (!_sameNumbers(m.center, [this.center.x, this.center.y])) this._dirty(_D_DATA);
    }
}

/// three.js r165 `Skeleton`. Rendering and raycasting take their bone
/// matrices from the mirrored bones in Rust; `update()` fills
/// `boneMatrices` for code that reads it.
export class Skeleton {
    constructor(bones = [], boneInverses = []) {
        this.uuid = MathUtils.generateUUID();
        this.bones = bones.slice(0);
        this.boneInverses = boneInverses.slice(0);
        this.boneMatrices = null;
        this.boneTexture = null;
        this.init();
    }
    init() {
        const bones = this.bones;
        this.boneMatrices = new Float32Array(bones.length * 16);
        // (calculateInverses makes one per bone)
        if (this.boneInverses.length === 0) this.calculateInverses();
        if (bones.length !== this.boneInverses.length) {
            console.warn('THREE.Skeleton: Number of inverse bone matrices does not match amount of bones.');
            this.boneInverses = [];
            for (let i = 0, il = this.bones.length; i < il; i++) this.boneInverses.push(new Matrix4());
        }
    }
    calculateInverses() {
        const bones = this.bones;
        const inverses = shimSkeletonInvertAll(_packMatrices(_boneWorlds(bones)), _bonesPresent(bones));
        this.boneInverses.length = 0;
        for (const m of inverses) this.boneInverses.push(new Matrix4().fromArray(m));
        _notifyUsers(this, _D_DATA, (o) => o.skeleton === this);
    }
    pose() {
        const bones = this.bones;
        const worlds = shimSkeletonInvertAll(_packMatrices(this.boneInverses), _bonesPresent(bones));
        for (const [i, bone] of bones.entries()) bone?.matrixWorld.fromArray(worlds[i]); // glue: marshal
        // each bone's parent's world matrix, where the parent is a Bone
        const parents = [], hasParent = [];
        for (const b of bones) {
            parents.push(b?.parent?.isBone ? b.parent.matrixWorld : null);
            hasParent.push(b?.parent?.isBone ? 1 : 0);
        }
        const posed = shimSkeletonLocals(_packMatrices(_boneWorlds(bones)), _packMatrices(parents), Uint8Array.from(hasParent));
        for (const [i, bone] of bones.entries()) { // glue: marshal
            const p = posed[i];
            bone?.matrix.fromArray(p);
            bone?.position.fromArray(p, 16);
            bone?.quaternion.fromArray(p, 19);
            bone?.scale.fromArray(p, 23);
        }
    }
    update() {
        const worlds = _packMatrices(_boneWorlds(this.bones));
        this.boneMatrices.set(shimSkeletonBoneMatrices(worlds, _packMatrices(this.boneInverses)));
    }
    clone() { return new Skeleton(this.bones, this.boneInverses); }
    getBoneByName(name) {
        const names = [];
        for (const b of this.bones) names.push(b.name);
        return this.bones[names.indexOf(name)];
    }
    dispose() {}
}

/// A bone's node id in `graph`, mirrored first; 0 for one that is no Object3D.
function _boneNodeId(bone, graph) {
    if (!(bone instanceof Object3D)) return 0;
    _mirrorEnsure(bone, graph);
    return bone._m.id;
}
/// The 16 numbers of each of `matrices`, packed (the identity's for a
/// hole), for the src/wasm/shim_object3d.rs kernels.
function _packMatrices(matrices) {
    const out = [];
    for (const m of matrices) out.push(...(m ?? _o3dM.identity()).elements);
    return Float64Array.from(out);
}
/// Each bone's matrixWorld (undefined for a hole in the list).
function _boneWorlds(bones) {
    const out = [];
    for (const b of bones) out.push(b?.matrixWorld);
    return out;
}
/// 1 for each bone there, 0 for a hole.
function _bonesPresent(bones) {
    const out = [];
    for (const b of bones) out.push(b ? 1 : 0);
    return Uint8Array.from(out);
}

const AttachedBindMode = 'attached';
const DetachedBindMode = 'detached';
const _skinIndex = new Vector4(), _skinWeight = new Vector4();

/// three.js r165 `SkinnedMesh`. The bones are mirrored nodes; Rust computes
/// the skinning palette from them (with the bind matrix and mode) at every
/// world update, for the renderers and the raycaster alike.
export class SkinnedMesh extends Mesh {
    constructor(geometry, material) {
        super(geometry, material);
        this.isSkinnedMesh = true;
        this.type = 'SkinnedMesh';
        this._bindMode = AttachedBindMode;
        this.bindMatrix = new Matrix4();
        this.bindMatrixInverse = new Matrix4();
        this.boundingBox = null;
        this.boundingSphere = null;
        this.skeleton = undefined;
    }
    get bindMode() { return this._bindMode; }
    set bindMode(v) { if (v !== this._bindMode) { this._bindMode = v; this._dirty(_D_DATA); } }
    bind(skeleton, bindMatrix) {
        this.skeleton = skeleton;
        if (bindMatrix === undefined) {
            this.updateMatrixWorld(true);
            this.skeleton.calculateInverses();
            bindMatrix = this.matrixWorld;
        }
        this.bindMatrix.copy(bindMatrix);
        this.bindMatrixInverse.copy(bindMatrix).invert();
        _useBy(skeleton, this);
        this._dirty(_D_DATA);
    }
    pose() { this.skeleton?.pose(); }
    /// three.js r165: the box / sphere of every vertex as posed now
    /// (`getVertexPosition`), walked in Rust over the mirrored node.
    computeBoundingBox() {
        if (this.boundingBox === null) this.boundingBox = new Box3();
        this.boundingBox.makeEmpty();
        const b = _objectVertexBounds(this, 0, null);
        if (b) this.boundingBox.set(_o3dV.set(b[0], b[1], b[2]), _o3dTarget.set(b[3], b[4], b[5]));
    }
    computeBoundingSphere() {
        if (this.boundingSphere === null) this.boundingSphere = new Sphere();
        this.boundingSphere.makeEmpty();
        const s = _objectVertexBounds(this, 1, null);
        if (s) { this.boundingSphere.center.set(s[0], s[1], s[2]); this.boundingSphere.radius = s[3]; }
    }
    normalizeSkinWeights() {
        const skinWeight = this.geometry.attributes.skinWeight;
        const a = Float64Array.from(skinWeight.array);
        shimSkinNormalizeWeights(a, skinWeight.itemSize, skinWeight.count);
        skinWeight.array.set(a);
        skinWeight.needsUpdate = true;
    }
    /// three.js r165: vertex `index`'s skinned position for `vector` (in
    /// the mesh's space), from the bones' world matrices as they stand.
    applyBoneTransform(index, vector) {
        const g = this.geometry, skeleton = this.skeleton;
        _skinIndex.fromBufferAttribute(g.attributes.skinIndex, index);
        _skinWeight.fromBufferAttribute(g.attributes.skinWeight, index);
        const s = _shimScratch();
        _v3Put(s, 0, vector);
        this.bindMatrix.toArray(s, 3);
        this.bindMatrixInverse.toArray(s, 19);
        _skinWeight.toArray(s, 35);
        _skinIndex.toArray(s, 39);
        shimSkinApplyBoneTransform(_packMatrices(_boneWorlds(skeleton.bones)), _packMatrices(skeleton.boneInverses));
        return vector.fromArray(_shimScratch());
    }
    updateMatrixWorld(force) {
        super.updateMatrixWorld(force);
        const s = _shimScratch();
        this.matrixWorld.toArray(s, 0);
        this.bindMatrix.toArray(s, 16);
        if (shimSkinBindInverse(this.bindMode)) this.bindMatrixInverse.fromArray(_shimScratch());
    }
    copy(source, recursive) {
        super.copy(source, recursive);
        this.bindMode = source.bindMode;
        this.bindMatrix.copy(source.bindMatrix);
        this.bindMatrixInverse.copy(source.bindMatrixInverse);
        this.skeleton = source.skeleton;
        this._dirty(_D_DATA);
        return this;
    }
    _mirrorKind() { return _wasmGeometryOf(this.geometry) ? 'skinned' : 'group'; }
    _mirrorCreate(w) {
        const g = _wasmGeometryOf(this.geometry);
        if (!g) return w.createGroup(false);
        const mat = Array.isArray(this.material) ? this.material[0] : this.material;
        return w.createSkinnedMesh(g, _wasmMaterialOf(mat));
    }
    _mirrorContent(w, h, flags, m) {
        if (m.kind === 'group') return;
        _mirrorMeshContent(this, w, h, flags, m);
        if (flags & (_D_DATA | _D_GEOMETRY)) {
            const skeleton = this.skeleton;
            const bones = skeleton?.bones ?? [];
            const ids = [], inverses = [];
            for (const [i, bone] of bones.entries()) {
                ids.push(_boneNodeId(bone, m.graph));
                inverses.push(skeleton.boneInverses[i]);
            }
            w.setSkeleton(h, new Float64Array(ids), Float32Array.from(_packMatrices(inverses)));
            w.setBindMatrix(h, Float32Array.from(this.bindMatrix.elements), this.bindMode === DetachedBindMode);
        }
    }
}

/// three.js r165 `InstancedMesh`. `instanceMatrix` / `instanceColor` reach
/// the node when flagged `needsUpdate` (and when the mesh is first
/// mirrored), as three.js uploads them; a raycast reads the matrices as they
/// are, as three.js's does.
/// threers extension (not in three.js): shell fur grown on `geometry`
/// (`threers::fur`). Options, all optional: `length`, `density` (strands per
/// UV unit), `thickness`, `taper`, `gravity` (Vector3 or [x, y, z]), `curl`,
/// `clumping`, `clumpSize`, `lengthVariation`, `seed`, `shells`, `rootColor`,
/// `tipColor`, `occlusion`, `specular`, `specularExponent`, `specularShift`,
/// `wind` (Vector3 or array), `windFrequency`, `flutter`, `stiffness`,
/// `damping`, `response`, `maxLag`, and `placement: 'surface'` with `cell` to
/// root strands over the surface rather than the UVs. The renderer animates
/// its wind, flutter and inertia at every `render`.
/**
 * A signed distance field built from parts (threers extension, over
 * `threers::sdf::Shape`): primitives, moves, and the operators that join
 * them, with `k` a blend width (0 for a hard join). Every method returns a
 * new field. Evaluating and meshing run in wasm, so a field built here costs
 * one call per mesh, not one per sample.
 *
 *     const dome = THREE.SDF.ellipsoid(0.6, 0.45, 0.6)
 *         .intersect(THREE.SDF.plane(0, -1, 0, 0))
 *         .subtract(THREE.SDF.ellipsoid(0.45, 0.25, 0.45), 0.04);
 *     scene.add(new THREE.Mesh(dome.toGeometry({ cell: 0.015 }), material));
 *
 * `distance(x, y, z)`, `distances(Float32Array)` for many points,
 * `bounds()` (a Box3, or null for a field with no end), `surfaceNets(cell,
 * box?)` for the arrays, and `toGeometry({ cell, box })` for a
 * BufferGeometry with normals.
 */
export class SDF {
    constructor(w) { this._w = w; this.isSDF = true; }
    static _api() {
        const W = _optional.WebSdf;
        if (!W) throw new Error('THREE.SDF: this wasm build has no WebSdf; rebuild web/pkg');
        return W;
    }
    static sphere(r) { return new SDF(SDF._api().sphere(r)); }
    static ellipsoid(rx, ry, rz) { return new SDF(SDF._api().ellipsoid(rx, ry, rz)); }
    /// half-extents, and how much its edges are rounded
    static box(hx, hy, hz, round = 0) { return new SDF(SDF._api().box(hx, hy, hz, round)); }
    /// from a to b (Vector3s or [x, y, z]), radius ra at a and rb at b
    static capsule(a, b, ra, rb = ra) {
        const p = (v) => (Array.isArray(v) ? v : [v.x, v.y, v.z]);
        return new SDF(SDF._api().capsule(...p(a), ...p(b), ra, rb));
    }
    static torus(major, minor) { return new SDF(SDF._api().torus(major, minor)); }
    static cylinder(halfHeight, r) { return new SDF(SDF._api().cylinder(halfHeight, r)); }
    /// the half-space below dot(p, n) + offset = 0
    static plane(nx, ny, nz, offset = 0) { return new SDF(SDF._api().plane(nx, ny, nz, offset)); }
    /// every field given, joined, the seams blended over k
    static unionAll(parts, k = 0) {
        if (!parts.length) throw new RangeError('THREE.SDF.unionAll: no parts');
        return parts.slice(1).reduce((a, b) => a.union(b, k), parts[0]); // glue: marshal
    }
    union(other, k = 0) { return new SDF(this._w.union(other._w, k)); }
    intersect(other, k = 0) { return new SDF(this._w.intersect(other._w, k)); }
    subtract(other, k = 0) { return new SDF(this._w.subtract(other._w, k)); }
    round(r) { return new SDF(this._w.round(r)); }
    onion(t) { return new SDF(this._w.onion(t)); }
    translate(x, y, z) { return x?.isVector3 ? new SDF(this._w.translate(x.x, x.y, x.z)) : new SDF(this._w.translate(x, y, z)); }
    /// a Quaternion, or an Euler
    rotate(q) {
        if (q?.isEuler) q = new Quaternion().setFromEuler(q);
        return new SDF(this._w.rotate(q.x, q.y, q.z, q.w));
    }
    scale(s) { return new SDF(this._w.scale(s)); }
    distance(x, y, z) { return x?.isVector3 ? this._w.distance(x.x, x.y, x.z) : this._w.distance(x, y, z); }
    distances(points) { return this._w.distances(points instanceof Float32Array ? points : Float32Array.from(points)); }
    bounds() {
        const b = this._w.bounds();
        return b.length ? new Box3(new Vector3(b[0], b[1], b[2]), new Vector3(b[3], b[4], b[5])) : null;
    }
    /// `{ position, normal, index }` as flat arrays; `box` a Box3 or omitted
    /// for the field's own bounds
    surfaceNets(cell, box = null) {
        const b = box ? [box.min.x, box.min.y, box.min.z, box.max.x, box.max.y, box.max.z] : [];
        const m = this._w.surfaceNets(cell, Float32Array.from(b));
        const out = { position: m.position, normal: m.normal, index: m.index };
        m.free?.();
        return out;
    }
    toGeometry({ cell = 0.02, box = null } = {}) {
        const m = this.surfaceNets(cell, box);
        const g = new BufferGeometry();
        g.setAttribute('position', new BufferAttribute(m.position, 3));
        g.setAttribute('normal', new BufferAttribute(m.normal, 3));
        g.setIndex(new BufferAttribute(m.index, 1));
        return g;
    }
}

/**
 * A soft body that tears and grows back (threers extension, over
 * `threers::softbody`): XPBD on tetrahedral lattices, solved in wasm. A
 * creature is a body with parts glued on and chains of particles rooted in
 * it, every shape a `THREE.SDF`:
 *
 *     const jelly = THREE.SoftBody.build({
 *         body: { field: bell, cell: 0.016, h: 0.07 },
 *         parts: [{ name: 'tentacle', field: tentacle, cell: 0.0095, h: 0.04 }],
 *         chains: [{ points: [[0, 0.1, 0.6], [0, 0.05, 0.8]], r0: 0.01, r1: 0.004 }],
 *         head: [[0, 0.4, 0], [0.2, 0.35, 0], [0, 0.35, 0.2]],   // a frame the chains turn with
 *         span: [[0.6, 0.05, 0], [-0.6, 0.05, 0]],                // the size readout
 *     });
 *     jelly.step(1 / 60);
 *
 * Drawing: `skin(i)` is part i's surface at rest (0 the body, 1 + n part n),
 * `bind(i, points, normals)` ties any other points to a lattice, and
 * `carry(binding, block, positions, normals)` moves them with a block — a
 * block being the body or one of each part's three slots (attached, and two
 * for torn-off copies; see `blocks()`).
 *
 * Hands: `raycast`, `grab`, `move`, `twist`, `release`, and the same for the
 * goo it throws (`grabDrop`, `moveDrop`, `releaseDrop`).
 */
export class SoftBody {
    static build({ body, parts = [], chains = [], head, span, seed = 7 }) {
        const B = _optional.WebSoftBuilder;
        if (!B) throw new Error('THREE.SoftBody: this wasm build has no WebSoftBuilder; rebuild web/pkg');
        const b = new B(body.field._w, body.cell ?? 0.016, body.h ?? 0.07);
        for (const p of parts) b.addPart(p.name, p.field._w, p.cell ?? 0.0095, p.h ?? 0.04); // glue: marshal
        for (const c of chains) b.addChain(Float64Array.from(c.points.flat()), c.r0, c.r1, c.stiff ?? 0.16); // glue: marshal
        b.setMarks(Float64Array.from([...head, ...span].flat()));
        const sb = new SoftBody(b.build(seed));
        b.free?.();
        return sb;
    }
    constructor(w) {
        this._w = w;
        this.parts = [];
        for (let i = 0; i < w.partCount; i++) this.parts.push(w.partName(i));
        this._limits = new Array(w.partCount).fill(0.07);
        this._edges = null;
    }
    step(dt) { this._w.step(dt); }
    reset() { this._w.reset(); }
    /// solve the lattice on the renderer's GPU (WebGPU compute), or back on
    /// the CPU; the GPU's positions arrive a frame later
    useGpu(renderer, on = true) { this._w.useGpu(renderer._w, on); }
    /// the same on a WebGPU device of its own (`SoftBody.requestComputeDevice()`),
    /// for a worker, which has no renderer
    useGpuDevice(device, on = true) { this._w.useGpuDevice(device, on); }
    static async requestComputeDevice() {
        const f = _optional.requestComputeDevice;
        if (!f) throw new Error('THREE.SoftBody: this wasm build has no requestComputeDevice; rebuild web/pkg');
        return await f();
    }
    get onGpu() { return this._w.onGpu; }
    /// frames the GPU solver's readbacks are behind (0 or 1 keeping up)
    get gpuLag() { return this._w.gpuLag; }
    startle() { this._w.flick(); }
    set walls(planes) { this._w.setWalls(planes ? Float32Array.from(planes) : new Float32Array(0)); }
    set substeps(n) { this._w.setSubsteps(n); }
    /// firmness, damping and regrowth, each 0..1
    setParams({ firmness = 0.5, damping = 0.4, regrow = 0.5 } = {}) { this._w.setParams(firmness, damping, regrow); }
    /// how far part n's glue stretches before a held part tears (0.07)
    setTearLimit(part, limit) { this._limits[part] = limit; this._w.setTearLimit(part, limit); }
    tearLimit(part) { return this._limits[part]; }
    /// 'sway' (a travelling wave toward -x, the default), 'still', or
    /// `{ weight(mid, dir), phase?(mid), pulse: { a, calm, omegaA, phaseA,
    /// powerA, b, omegaB, phaseB, powerB } }`: each body edge shortens by
    /// weight · (a·(1 − calm·s)·wave(ωa·t − φa·q, pa) + b·s·wave(ωb·t − φb·q, pb)),
    /// s the startle squared, q the edge's phase, wave sin (p = 0) or a beat
    /// max(0, sin)^p.
    set muscles(m) {
        if (m === 'sway') return this._w.setSway();
        if (m === 'still' || !m) return this._w.setStill();
        const E = this._edges ??= this._w.bodyEdges();
        // per edge, its weight and phase, in the callbacks' order
        const edges = shimSoftBodyEdges(E), w = new Float32Array(edges.length), q = new Float32Array(edges.length);
        for (const [e, [mid, dir]] of edges.entries()) {
            w[e] = m.weight(mid, dir);
            q[e] = m.phase ? m.phase(mid) : 0;
        }
        const p = { a: 0, calm: 0, omegaA: 0, phaseA: 0, powerA: 0, b: 0, omegaB: 0, phaseB: 0, powerB: 0, ...m.pulse };
        this._w.setPulse(w, q, p.a, p.calm, p.omegaA, p.phaseA, p.powerA, p.b, p.omegaB, p.phaseB, p.powerB);
    }
    /// per block: `{ active, part (−1 the body), slot (0 attached), grow,
    /// scale, strain, twitch }`
    blocks() {
        const a = this._w.blocks(), out = [];
        for (let i = 0; i < a.length; i += 7) out.push({ active: !!a[i], part: a[i + 1], slot: a[i + 2], grow: a[i + 3], scale: a[i + 4], strain: a[i + 5], twitch: a[i + 6] });
        return out;
    }
    skin(i) { return { position: this._w.skinPositions(i), normal: this._w.skinNormals(i), index: this._w.skinIndex(i) }; }
    /// tie points (and their rest normals) to the body's (0) or part n's
    /// (1 + n) lattice; the skins are bound already, as binding i
    bind(i, points, normals = null) {
        return this._w.bind(i, Float32Array.from(points), normals ? Float32Array.from(normals) : new Float32Array(0));
    }
    carry(binding, block, positions, normals = null) { this._w.carry(binding, block, positions, normals ?? new Float32Array(0)); }
    /// chain segments `[ax, ay, az, ra, bx, by, bz, rb, …]`, now or at rest
    segments(rest = false) { return this._w.segments(rest); }
    /// the goo: `[x, y, z, r, …]`
    drops() { return this._w.drops(); }
    latticeLines() { return this._w.latticeLines(); }
    /// `{ kind: 'part', block, point }`, `{ kind: 'drop', index, point }` or null
    raycast(o, d) {
        const r = this._w.raycast(o[0], o[1], o[2], d[0], d[1], d[2]);
        if (r[0] < 0) return null;
        const point = [r[3], r[4], r[5]];
        return r[0] === 0 ? { kind: 'part', block: r[1], t: r[2], point } : { kind: 'drop', index: r[1], t: r[2], point };
    }
    grab(block, point, axis = [0, 0, 1]) { this._w.grab(block, point[0], point[1], point[2], axis[0], axis[1], axis[2]); }
    move(point) { this._w.moveGrab(point[0], point[1], point[2]); }
    twist(angle) { this._w.twistGrab(angle); }
    /// what is held: `{ block, angle, strain }`, or null
    get held() { const h = this._w.held(); return h[0] < 0 ? null : { block: h[0], angle: h[1], strain: h[2] }; }
    release() { this._w.release(); }
    grabDrop(i, point) { this._w.grabDrop(i, point[0], point[1], point[2]); }
    moveDrop(point) { this._w.moveDrop(point[0], point[1], point[2]); }
    /// let go of a drop; returns how fast it was moving
    releaseDrop() { return this._w.releaseDrop(); }
    /// `{ volume, length, attached, growing (null or 0..1), loose }`
    measure() {
        const m = this._w.measure();
        return { volume: m[0], length: m[1], attached: m[2], growing: m[3] < 0 ? null : m[3], loose: m[4] };
    }
    /// since the last call: `{ type: 'tick'|'plop'|'plip'|'tear'|'regrown', part, r, speed }`
    events() {
        const a = this._w.events(), out = [];
        for (let i = 0; i < a.length; i += 4) out.push({ type: _SOFT_BODY_EVENTS[a[i]], part: a[i + 1], r: a[i + 2], speed: a[i + 3] });
        return out;
    }
    /// for sound: the last landing speed, the startle, the time, the body's bounce
    feel() { const f = this._w.feel(); return { impact: f[0], startle: f[1], time: f[2], bounce: f[3] }; }
    get regrown() { return this._w.regrown; }
    get time() { return this._w.time; }
    dispose() { this._w.free?.(); }
}
/// `SoftBody.events()`'s types, by the code the wasm gives.
const _SOFT_BODY_EVENTS = ['tick', 'plop', 'plip', 'tear', 'regrown'];

/// An option given as a Vector3 or [x, y, z], as an array; `d` when not given.
function _xyzArray(v, d) { return Array.isArray(v) || v == null ? (v ?? d) : [v.x, v.y, v.z]; }

export class Fur extends Object3D {
    constructor(geometry, options = {}) {
        super();
        this.isFur = true;
        this.type = 'Fur';
        this.geometry = geometry;
        this.options = { ...options };
        // Fur casts and receives shadows by default — the coat shadowing what
        // is under it and itself; `shadowHeight: 0` casts none.
        this.castShadow = options.shadowHeight !== 0;
        this.receiveShadow = true;
    }
    _furMaterial() {
        const F = _optional.WebFurMaterial;
        if (!F) return null;
        const o = this.options;
        const f = new F();
        const v3 = _xyzArray;
        if (o.length != null) f.setLength(o.length);
        if (o.density != null) f.setDensity(o.density);
        if (o.thickness != null) f.setThickness(o.thickness);
        if (o.taper != null) f.setTaper(o.taper);
        if (o.gravity != null) f.setGravity(...v3(o.gravity));
        if (o.curl != null) f.setCurl(o.curl);
        if (o.clumping != null || o.clumpSize != null) f.setClumping(o.clumping ?? 0.3, o.clumpSize ?? 4);
        if (o.lengthVariation != null) f.setLengthVariation(o.lengthVariation);
        if (o.seed != null) f.setSeed(o.seed >>> 0);
        if (o.shells != null) f.setShells(o.shells);
        if (o.rootColor != null || o.tipColor != null) {
            f.setColors(_color(o.rootColor ?? 0x2b1d10), _color(o.tipColor ?? 0xb08a5a));
        }
        if (o.occlusion != null) f.setOcclusion(o.occlusion);
        if (o.specular != null || o.specularExponent != null || o.specularShift != null) {
            f.setSpecular(o.specular ?? 0.25, o.specularExponent ?? 60, o.specularShift ?? 0.1);
        }
        if (o.wind != null || o.windFrequency != null) f.setWind(...v3(o.wind, [0, 0, 0]), o.windFrequency ?? 0.6);
        if (o.flutter != null) f.setFlutter(o.flutter);
        if (o.stiffness != null || o.damping != null || o.response != null || o.maxLag != null) {
            f.setDynamics(o.stiffness ?? 80, o.damping ?? 0.35, o.response ?? 1, o.maxLag ?? 1.2);
        }
        if (o.placement === 'surface') f.setSurfacePlacement(o.cell ?? 0.02);
        if (o.shadowHeight != null) f.setShadowHeight(o.shadowHeight);
        if (o.lod != null) f.setLod(!!o.lod);
        if (o.drag != null || o.turbulence != null) f.setAir?.(o.drag ?? 0.15, o.turbulence ?? 0.35);
        return f;
    }
    /// A hand in the coat: within `radius` of `point` (world), strands are
    /// pushed by `push` (a Vector3 or [x, y, z]: a pull per unit of their
    /// length, along the hand's motion) and parted away from it by `part`.
    /// Call it as the hand moves; let go and the strands spring back.
    stroke(point, push = [0, 0, 0], radius = 0.3, part = 0.5) {
        const m = this._m;
        if (!m?.graph?.w?.strokeFur) return;
        const p = Array.isArray(push) ? push : [push.x, push.y, push.z];
        m.graph.w.strokeFur(m.handle, point.x, point.y, point.z, radius, p[0], p[1], p[2], part);
    }
    _mirrorKind() { return _wasmGeometryOf(this.geometry) && _optional.WebFurMaterial ? 'fur' : 'group'; }
    _mirrorCreate(w) {
        const g = _wasmGeometryOf(this.geometry);
        const f = g && w.createFur ? this._furMaterial() : null;
        return f ? w.createFur(g, f) : w.createGroup(false);
    }
}

/// Strand hair (a threers extension): `count` strands grown on `geometry`,
/// drawn as camera-facing ribbons. Takes `Fur`'s options (shells, density,
/// thickness and placement aside) plus `count`, `segments`, `width` and
/// `shadowStrands` (the share of strands that cast shadows, 0.25; 0 for none).
///
/// Given a `SkinnedMesh` instead of a geometry, the hair grows on its mesh,
/// is added as its child, and follows its animation: each strand carried by
/// its triangle and trailing its root on a spring (`stiffness`, `damping`).
/// Leave its transform at the identity.
export class Hair extends Fur {
    constructor(geometryOrSkinnedMesh, options = {}) {
        const skinned = geometryOrSkinnedMesh?.isSkinnedMesh ? geometryOrSkinnedMesh : null;
        super(skinned ? null : geometryOrSkinnedMesh, options);
        this.isHair = true;
        this.type = 'Hair';
        // Hair casts by default (its tubes are made for it); `shadowStrands: 0`
        // makes none, `castShadow = false` turns them off.
        this.castShadow = options.shadowStrands !== 0;
        this.skinnedMesh = skinned;
        skinned?.add(this);
    }
    _mirrorKind() {
        const grows = this.skinnedMesh || _wasmGeometryOf(this.geometry);
        return grows && _optional.WebFurMaterial ? 'hair' : 'group';
    }
    _mirrorCreate(w) {
        const o = this.options;
        const args = [(o.count ?? 4000) >>> 0, (o.segments ?? 8) >>> 0, o.width ?? 0.006, o.shadowStrands];
        // Skinned: on the mesh's node in this graph (made before its
        // children are), while this is still its child.
        const sm = this.skinnedMesh;
        if (sm) {
            const m = sm._m;
            const f = m && m.graph.w === w && this.parent === sm && w.createSkinnedHair ? this._furMaterial() : null;
            return f ? w.createSkinnedHair(m.handle, f, ...args) : w.createGroup(false);
        }
        const g = _wasmGeometryOf(this.geometry);
        const f = g && w.createHair ? this._furMaterial() : null;
        return f ? w.createHair(g, f, ...args) : w.createGroup(false);
    }
}

/// Particles (a threers extension, `threers::particles`): a system made from
/// a preset — `'fire'`, `'embers'`, `'heatHaze'`, `'smoke'`, `'sparks'`, `'rain'`, `'snowfall'`,
/// `'sandStream'`, `'dust'`, `'fountain'` — or `'custom'`, simulated with
/// gravity, air drag set by each particle's terminal speed, wind and
/// turbulence, and drawn as one instanced draw. Its emitters sit where this
/// object is: move it and they follow (particles already out stay where they
/// are). The renderer steps it at every `render`.
///
/// Preset options: `radius` (fire, smoke), `size` ([x, z] metres: rain,
/// snowfall), `height` (rain, snowfall: how far above the object they start;
/// fountain: how high it throws), `rate` (per second), `depthPerSecond`
/// (snowfall: metres of snow a second), `flow` (sandStream: m³ a second),
/// `count` (dust), `wind` ([x, y, z] m/s). Any system: `gravity`,
/// `turbulence` ({ strength, scale, churn }), `color` ([r, g, b, a], linear),
/// `colorOverLife` ([[t, r, g, b, a], …]), `sizeOverLife` ([[t, s], …]),
/// `particleSize` ([min, max] metres), `lifetime` ([min, max] s), `speed`,
/// `terminalSpeed`, `look` ({ kind, blend, softness, shutter, intensity,
/// lit, detail, stretch }), `flutter` (m/s²), `cooling` ({ time,
/// coldGravity }), `boundaryLayer` ({ ground, roughness, reference }),
/// `spray` ({ count, speed, angle, lifetime, size }), `shading` ({ scattering,
/// selfShadow, glint, flake, castsShadow }), `temperatureOverLife`
/// ([[t, kelvin], …]), `maxParticles`, `seed`,
/// and `settleOn` — a `SnowCover` or `SandBed` to land in.
export class Particles extends Object3D {
    constructor(preset = 'custom', options = {}) {
        super();
        this.isParticles = true;
        this.type = 'Particles';
        this.preset = preset;
        this.options = { ...options };
        this.frustumCulled = false;
        this.receiveShadow = true;
        if (options.settleOn) this.settleOn(options.settleOn);
    }
    _system() {
        const P = _optional.WebParticleSystem;
        if (!P) return null;
        const o = this.options;
        const v3 = _xyzArray;
        const wind = v3(o.wind, [0, 0, 0]);
        // [constructor, ...arguments], every default filled in; none for 'custom'
        const preset = shimParticlesPreset(this.preset, o.radius, o.size?.[0], o.size?.[1], o.height, o.rate,
            o.depthPerSecond, o.flow, o.count, Float64Array.from(wind));
        const s = preset ? P[preset[0]](...preset.slice(1)) : new P();
        if (!preset) s.setEmitterPoint(0, 0, 0);
        if (o.wind != null && this.preset !== 'rain' && this.preset !== 'snowfall') s.setWind(...wind);
        if (o.gravity != null) s.setGravity(...v3(o.gravity));
        if (o.turbulence) s.setTurbulence(o.turbulence.strength ?? 0.3, o.turbulence.scale ?? 1, o.turbulence.churn ?? 0.3);
        if (o.look) {
            const l = o.look;
            s.setLook(l.kind ?? 'billboard', l.blend ?? 'alpha', l.softness ?? 1, l.shutter ?? 0.02, l.intensity ?? 1, !!l.lit,
                l.detail ?? 0, l.stretch ?? 0);
        }
        if (o.rate != null && this.preset === 'custom') s.setRate(o.rate);
        if (o.particleSize) s.setSize(o.particleSize[0], o.particleSize[1] ?? o.particleSize[0]);
        if (o.lifetime) s.setLifetime(o.lifetime[0], o.lifetime[1] ?? o.lifetime[0]);
        if (o.speed) s.setSpeed(o.speed[0], o.speed[1] ?? o.speed[0]);
        if (o.terminalSpeed) s.setTerminalSpeed(o.terminalSpeed[0], o.terminalSpeed[1] ?? o.terminalSpeed[0]);
        if (o.color) s.setColor(o.color[0], o.color[1], o.color[2], o.color[3] ?? 1);
        if (o.colorOverLife) s.setColorOverLife(Float32Array.from(o.colorOverLife.flat()));
        if (o.sizeOverLife) s.setSizeOverLife(Float32Array.from(o.sizeOverLife.flat()));
        if (o.shading) {
            const h = o.shading;
            s.setShading(h.scattering ?? 0, h.selfShadow ?? 0, h.glint ?? 0, !!h.flake, !!h.castsShadow);
        }
        if (o.temperatureOverLife) s.setTemperatureOverLife(Float32Array.from(o.temperatureOverLife.flat()));
        if (o.flutter != null) s.setFlutter(o.flutter);
        if (o.cooling) s.setCooling(o.cooling.time ?? 1, ...v3(o.cooling.coldGravity, [0, 0, 0]));
        if (o.boundaryLayer) {
            const b = o.boundaryLayer;
            s.setBoundaryLayer(b.ground ?? 0, b.roughness ?? 0.01, b.reference ?? 10);
        }
        if (o.spray) {
            const p = o.spray;
            s.setSpray(...(p.count ?? [1, 3]), ...(p.speed ?? [0.5, 1.5]), p.angle ?? 1, ...(p.lifetime ?? [0.2, 0.5]), p.size ?? 0.6);
        }
        if (o.maxParticles != null) s.setMaxParticles(o.maxParticles >>> 0);
        if (o.seed != null) s.setSeed(o.seed >>> 0);
        return s;
    }
    /// Drive `light` (a PointLight or SpotLight in the same scene): it sits
    /// at this system's glowing centre with about `intensity`, flickering as
    /// the flames come and go.
    lights(light, intensity = 6) {
        this._light = [light, intensity];
        _particleLinks.add(this);
    }
    /// Land in `layer` (a `SnowCover` or `SandBed`) and pile up there.
    settleOn(layer) {
        this._settleOn = layer;
        _particleLinks.add(this);
    }
    /// Particles alive now.
    get count() {
        const m = this._m;
        return m?.graph?.w?.particleCount ? m.graph.w.particleCount(m.handle) : 0;
    }
    /// `count` particles at once.
    burst(count) {
        const m = this._m;
        m?.graph?.w?.burstParticles?.(m.handle, count >>> 0);
    }
    /// Particles a second: 0 stops the flow.
    setRate(rate) {
        const m = this._m;
        m?.graph?.w?.setParticleRate?.(m.handle, rate);
    }
    setWind(x, y, z) {
        const m = this._m;
        m?.graph?.w?.setParticleWind?.(m.handle, x, y, z);
    }
    /// Link to the layer it settles on and the light it drives, each once
    /// both are in the same wasm scene; off `_particleLinks` when both are.
    _link() {
        const a = this._m;
        if (!a) return;
        const b = this._settleOn?._m;
        if (b && a.graph === b.graph && a.graph.w.settleParticles) {
            a.graph.w.settleParticles(a.handle, b.handle);
            this._settleOn = null;
        }
        const l = this._light?.[0]._m;
        if (l && a.graph === l.graph && a.graph.w.lightParticles) {
            a.graph.w.lightParticles(a.handle, l.handle, this._light[1]);
            this._light = null;
        }
        if (!this._settleOn && !this._light) _particleLinks.delete(this);
    }
    _mirrorKind() { return _optional.WebParticleSystem ? 'particles' : 'group'; }
    _mirrorCreate(w) {
        const s = w.createParticles ? this._system() : null;
        return s ? w.createParticles(s) : w.createGroup(false);
    }
}

/// Snow lying in the scene (a threers extension): a grid `size` ([x, z]
/// metres, centred on `center` [x, z]) of `resolution` cells along its longer
/// side, resting on whatever is below it — found by rays cast down from
/// `castFrom` metres the first time the scene is drawn. Snowfall settled on
/// it (`Particles.settleOn`) piles up, and slumps where steeper than snow
/// holds. Leave its transform at the identity.
export class SnowCover extends Object3D {
    constructor(options = {}) {
        super();
        this.isSnowCover = true;
        this.type = 'SnowCover';
        this.options = { size: [16, 16], center: [0, 0], resolution: 256, castFrom: 30, ...options };
        this.castShadow = true;
        this.receiveShadow = true;
    }
    /// A wind drifting the lying snow toward `direction` (`'+x'`, `'-x'`,
    /// `'+z'`, `'-z'`): `slabsPerSecond` small slabs lifted and carried
    /// downwind, piling in the lee of whatever stands in it.
    drift(direction = '+x', slabsPerSecond = 20000) {
        this._wind = [direction, slabsPerSecond];
        const m = this._m;
        if (m?.graph?.w?.setLayerWind) m.graph.w.setLayerWind(m.handle, direction, slabsPerSecond);
    }
    /// Snow lying now, m³.
    get volume() {
        const m = this._m;
        return m?.graph?.w?.layerVolume ? m.graph.w.layerVolume(m.handle) : 0;
    }
    _mirrorKind() { return _optional.WebParticleSystem ? 'snowcover' : 'group'; }
    _mirrorCreate(w) {
        const o = this.options;
        if (!w.createSnowCover) return w.createGroup(false);
        const h = w.createSnowCover(o.center[0], o.center[1], o.size[0], o.size[1], o.resolution >>> 0, o.castFrom);
        if (this._wind) w.setLayerWind(h, ...this._wind);
        return h;
    }
}

/// Sand lying in the scene (a threers extension): as `SnowCover`, piling
/// poured sand at its angle of repose (34°). `spread(depth, roughness)` lays
/// a sheet; `blow(direction, slabsPerSecond)` sets a wind (`'+x'`, `'-x'`,
/// `'+z'`, `'-z'`) that shapes it into dunes.
export class SandBed extends SnowCover {
    constructor(options = {}) {
        super(options);
        this.isSnowCover = false;
        this.isSandBed = true;
        this.type = 'SandBed';
    }
    spread(depth, roughness = 0) {
        this._spread = [depth, roughness];
        const m = this._m;
        if (m?.graph?.w?.spreadSand) m.graph.w.spreadSand(m.handle, depth, roughness);
    }
    /// Shape the sand now: `slabs` slab moves of wind toward `direction`
    /// (dunes from a flat sheet take a few million on a 200-cell grid).
    shape(direction = '+x', slabs = 2000000) {
        this._shape = [direction, slabs >>> 0];
        const m = this._m;
        if (m?.graph?.w?.blowSand) m.graph.w.blowSand(m.handle, direction, slabs >>> 0);
    }
    blow(direction = '+x', slabsPerSecond = 20000) {
        this._wind = [direction, slabsPerSecond];
        const m = this._m;
        if (m?.graph?.w?.setLayerWind) m.graph.w.setLayerWind(m.handle, direction, slabsPerSecond);
    }
    /// Grow a dune field on it (replacing its sand): `wavelength` and
    /// `height` in metres, crests drawn out `stretch` times across the wind,
    /// worked by the wind toward `wind` (`'+x'`, …) for `shaping` slab moves
    /// a cell.
    dunes(options = {}) {
        const o = { wavelength: 110, height: 14, stretch: 2.2, shaping: 24, seed: 7, wind: '+x', ...options };
        this._dunes = [o.wavelength, o.height, o.stretch, o.shaping, o.seed >>> 0, o.wind];
        const m = this._m;
        if (m?.graph?.w?.shapeDunes) m.graph.w.shapeDunes(m.handle, ...this._dunes);
    }
    /// Its look: `color` and `shadowColor` ([r, g, b] linear), `ripples`
    /// (0–1), `rippleWavelength` (m), `streaks` (sand streaking up the
    /// windward faces, 0 for none), `stylize` (Journey's high-contrast
    /// shading, 0–1), `fogGlow` (the haze brighter toward the sun).
    look(options = {}) {
        const o = {
            color: [0.72, 0.42, 0.18], shadowColor: [0.34, 0.22, 0.13], ripples: 0.7, rippleWavelength: 0.08,
            streaks: 0, stylize: 0, fogGlow: 0, ...this._look, ...options,
        };
        this._look = o;
        const m = this._m;
        if (m?.graph?.w?.setSandLook) m.graph.w.setSandLook(m.handle, ...this._lookArgs());
    }
    _lookArgs() {
        const o = this._look;
        return [...o.color, ...o.shadowColor, o.ripples, o.rippleWavelength, o.streaks, o.stylize, o.fogGlow];
    }
    _mirrorKind() { return _optional.WebParticleSystem ? 'sandbed' : 'group'; }
    _mirrorCreate(w) {
        const o = this.options;
        if (!w.createSandBed) return w.createGroup(false);
        const h = w.createSandBed(o.center[0], o.center[1], o.size[0], o.size[1], o.resolution >>> 0, o.castFrom);
        if (o.ripples != null || o.rippleWind) {
            const rw = o.rippleWind ?? [1, 0, 0];
            w.setSandRipples(h, o.ripples ?? 0.7, rw[0], rw[2] ?? rw[1] ?? 0);
        }
        if (this._spread) w.spreadSand(h, ...this._spread);
        if (this._dunes && w.shapeDunes) w.shapeDunes(h, ...this._dunes);
        if (this._shape) w.blowSand(h, ...this._shape);
        if (this._wind) w.setLayerWind(h, ...this._wind);
        if (this._look && w.setSandLook) w.setSandLook(h, ...this._lookArgs());
        return h;
    }
}

/// A time of day over the desert (a threers extension): `'dawn'`, `'day'`,
/// `'sunset'` or `'night'` — the sun, the sky, the haze and the sand, for
/// lighting a scene. Colours are linear.
export function desertTime(name = 'day') {
    const f = _optional.desertTime ? _optional.desertTime(name) : null;
    if (!f) return null;
    const c = (i) => [f[i], f[i + 1], f[i + 2]];
    return {
        sun: c(0), sunColor: c(3), sunIntensity: f[6], zenith: c(7), horizon: c(10), haze: f[13], glow: f[14],
        skyLight: c(15), groundLight: c(18), skyIntensity: f[21], sand: c(22), shadow: c(25), stars: f[28],
    };
}

/// The desert's sky (a threers extension): a dome `radius` metres across for
/// a time of day, its horizon the haze the sand fades into. Keep it on the
/// camera (`sky.position.copy(camera.position)`) and the camera's far plane
/// beyond it.
export class DesertSky extends Object3D {
    constructor(time = 'day', radius = 2200) {
        super();
        this.isDesertSky = true;
        this.type = 'DesertSky';
        this.time = time;
        this.radius = radius;
        this.frustumCulled = false;
    }
    setTime(time) {
        this.time = time;
        const m = this._m;
        m?.graph?.w?.setDesertSky?.(m.handle, time);
    }
    _mirrorKind() { return _optional.WebParticleSystem ? 'desertsky' : 'group'; }
    _mirrorCreate(w) {
        return w.createDesertSky ? w.createDesertSky(this.time, this.radius) : w.createGroup(false);
    }
}

/// Sand blown off the crests of the dunes on `bed` (a `SandBed` with
/// `dunes()`, added to the scene first) into `wind` ([x, y, z] m/s): `rate`
/// puffs a second, in `color` ([r, g, b] linear).
export class Spindrift extends Object3D {
    constructor(bed, options = {}) {
        super();
        this.isSpindrift = true;
        this.type = 'Spindrift';
        this.bed = bed;
        this.options = { wind: [9, 0, 1.5], rate: 3000, color: [0.8, 0.5, 0.25], ...options };
        this.frustumCulled = false;
        this.receiveShadow = true;
    }
    _mirrorKind() { return _optional.WebParticleSystem ? 'particles' : 'group'; }
    _mirrorCreate(w) {
        const b = this.bed?._m;
        const o = this.options;
        if (!w.createSpindrift || !b) return w.createGroup(false);
        return w.createSpindrift(b.handle, ...o.wind, o.rate, ...o.color);
    }
}

/// Snow or rain filling a box of air round the camera (a threers
/// extension): `count` flakes or drops placed by the GPU each frame, so a
/// hundred thousand cost nothing on the CPU. They do not land — for snow
/// that piles up, add a few thousand `Particles('snowfall')` settling on a
/// `SnowCover` as well. Options: `halfWidth`, `halfDepth`, `height`,
/// `floor` (metres) and `wind` ([x, y, z] m/s).
export class Weather extends Object3D {
    constructor(kind = 'snow', count = 50000, options = {}) {
        super();
        this.isWeather = true;
        this.type = 'Weather';
        this.kind = kind;
        this.options = { count, halfWidth: 15, halfDepth: 15, height: 12, floor: 0, wind: [0.4, 0, 0.1], ...options };
        this.frustumCulled = false;
    }
    setWind(x, y, z) {
        this.options.wind = [x, y, z];
        const m = this._m;
        m?.graph?.w?.setWeatherWind?.(m.handle, x, y, z);
    }
    _mirrorKind() { return _optional.WebParticleSystem ? 'weather' : 'group'; }
    _mirrorCreate(w) {
        const o = this.options;
        if (!w.createWeather) return w.createGroup(false);
        return w.createWeather(this.kind, o.count >>> 0, o.halfWidth, o.halfDepth, o.height, o.floor, ...o.wind);
    }
}

/// Particles waiting to be linked to the layer they settle on: both have to
/// be in the same wasm scene first.
const _particleLinks = new Set();
function _linkParticles() {
    for (const p of _particleLinks) p._link(); // glue: marshal
}

/// One per-instance custom column (`InstancedMesh.setCustom`) to the wasm
/// mesh, for its first `n` instances.
function _instanceCustomTo(w, h, slot, col, n) {
    if (col) w.setInstanceCustom(h, slot, col.components, col.array.slice(0, n * col.components));
}
export class InstancedMesh extends Mesh {
    constructor(geometry, material, count) {
        super(geometry, material);
        this.isInstancedMesh = true;
        this._instanceMatrix = null;
        this._instanceColor = null;
        this.instanceMatrix = new InstancedBufferAttribute(shimInstanceIdentities(count | 0), 16);
        this.morphTexture = null;
        this._count = count | 0;
        this.boundingBox = null;
        this.boundingSphere = null;
    }
    get count() { return this._count; }
    set count(v) { if (v !== this._count) { this._count = v; this._dirty(_D_DATA); } }
    get instanceMatrix() { return this._instanceMatrix; }
    set instanceMatrix(a) { this._instanceMatrix = a; a?._owners?.add(this); this._dirty(_D_DATA); }
    get instanceColor() { return this._instanceColor; }
    set instanceColor(a) { this._instanceColor = a; a?._owners?.add(this); this._dirty(_D_DATA); }
    /// An instance buffer was flagged `needsUpdate`.
    _attributeChanged() { this._dirty(_D_DATA); }
    getMatrixAt(index, matrix) { matrix.fromArray(this.instanceMatrix.array, index * 16); }
    setMatrixAt(index, matrix) { matrix.toArray(this.instanceMatrix.array, index * 16); }
    getColorAt(index, color) { color.fromArray(this.instanceColor.array, index * 3); }
    setColorAt(index, color) {
        if (this.instanceColor === null) {
            this.instanceColor = new InstancedBufferAttribute(new Float32Array(this.instanceMatrix.count * 3).fill(1), 3);
        }
        color.toArray(this.instanceColor.array, index * 3);
    }
    computeBoundingBox() {
        if (this.boundingBox === null) this.boundingBox = new Box3();
        const box = _geometryBoundingBox(this.geometry);
        const geometry = Float64Array.from([...box.min.toArray(), ...box.max.toArray()]);
        const b = shimInstancedBoundingBox(geometry, this.instanceMatrix.array, this.count);
        this.boundingBox.min.fromArray(b);
        this.boundingBox.max.fromArray(b, 3);
    }
    computeBoundingSphere() {
        if (this.boundingSphere === null) this.boundingSphere = new Sphere();
        const sphere = _geometryBoundingSphere(this.geometry);
        const geometry = Float64Array.from([...sphere.center.toArray(), sphere.radius]);
        const s = shimInstancedBoundingSphere(geometry, this.instanceMatrix.array, this.count);
        this.boundingSphere.center.fromArray(s);
        this.boundingSphere.radius = s[3];
    }
    copy(source, recursive) {
        super.copy(source, recursive);
        this.instanceMatrix =new InstancedBufferAttribute(Float32Array.from(source.instanceMatrix.array), 16);
        if (source.instanceColor !== null) this.instanceColor = new InstancedBufferAttribute(Float32Array.from(source.instanceColor.array), 3);
        this.count = source.count;
        return this;
    }
    dispose() { this.dispatchEvent?.({ type: 'dispose' }); }
    _mirrorKind() { return _wasmGeometryOf(this.geometry) ? 'instanced' : 'group'; }
    _mirrorCreate(w) {
        const g = _wasmGeometryOf(this.geometry);
        if (!g) return w.createGroup(false);
        const mat = Array.isArray(this.material) ? this.material[0] : this.material;
        return w.createInstancedMesh(g, _wasmMaterialOf(mat), this.count);
    }
    _mirrorContent(w, h, flags, m) {
        if (m.kind === 'group') return;
        _mirrorMeshContent(this, w, h, flags, m);
        if (flags & _D_DATA) {
            const n = shimInstanceDrawCount(this.count, this.instanceMatrix.count);
            // one copy: it goes to the wasm side (which copies it in) and is
            // kept for the raycast comparison
            const matrices = this.instanceMatrix.array.slice(0, n * 16);
            w.setInstanceMatrices(h, matrices);
            m.instances = matrices;
            const c = this.instanceColor;
            w.setInstanceColors(h, c ? c.array.slice(0, n * 3) : new Float32Array(0));
            // the two per-instance custom columns a ShaderMaterial reads as
            // `in.icustom0` / `in.icustom1` (`setCustom`)
            this._custom?.forEach((col, slot) => _instanceCustomTo(w, h, slot, col, n)); // glue: marshal
        }
    }
    /// Per-instance custom column `slot` (0 or 1) for a `ShaderMaterial`:
    /// `components` (1–4) floats an instance from `array`, read in WGSL as
    /// `in.icustom0` / `in.icustom1`. threers' own; three.js has no such slot.
    setCustom(slot, components, array) {
        if (slot !== 0 && slot !== 1) throw new RangeError('InstancedMesh custom slots are 0 and 1');
        (this._custom ??= [])[slot] = { components, array: array instanceof Float32Array ? array : Float32Array.from(array) };
        this._dirty(_D_DATA);
    }
    /// Before a cast: matrices edited in place reach the node (three.js's
    /// raycast reads the array, flagged or not).
    _rcPrepare() {
        const m = this._m;
        if (!m || m.kind === 'group') return;
        const n = shimInstanceDrawCount(this.count, this.instanceMatrix.count);
        if (!_sameNumbers(m.instances, this.instanceMatrix.array.subarray(0, n * 16))) _mirrorPush(this, _D_DATA);
    }
}

/// three.js r165 `BatchedMesh` (the r165 API: `addGeometry` gives the id each
/// draw is addressed by). Each geometry is drawn by an internal mesh node
/// under this one — not one of its `children` — placed by its matrix.
export class BatchedMesh extends Mesh {
    constructor(maxInstanceCount, _maxVertexCount, _maxIndexCount, material) {
        if (_maxIndexCount && typeof _maxIndexCount !== 'number') material = _maxIndexCount;
        super(new BufferGeometry(), material);
        this.isBatchedMesh = true;
        this.type = 'BatchedMesh';
        this._maxInstanceCount = maxInstanceCount;
        this._slots = [];
    }
    addGeometry(geometry) {
        const id = this._slots.length;
        const mesh = new Mesh(geometry, this.material);
        mesh.matrixAutoUpdate = false;
        mesh.parent = this;
        this._slots.push(mesh);
        this._dirty(_D_CHILDREN);
        return id;
    }
    setMatrixAt(id, matrix) {
        const s = this._slots[id];
        if (!s) return this;
        s.matrix.copy(matrix);
        s._dirty(_D_TRS);
        return this;
    }
    getMatrixAt(id, matrix) { const s = this._slots[id]; return s ? matrix.copy(s.matrix) : null; }
    setVisibleAt(id, value) { const s = this._slots[id]; if (s) s.visible = value; return this; }
    getVisibleAt(id) { return this._slots[id]?.visible ?? false; }
    set material(m) {
        this._material = m;
        for (const s of this._slots ?? []) s.material = m; // glue: marshal
        this._dirty(_D_MATERIAL);
    }
    get material() { return this._material; }
    _mirrorExtraChildren() { return this._slots; }
    _mirrorKind() { return 'group'; }
    _mirrorCreate(w) { return w.createGroup(false); }
    /// Each visible draw, hits reported on this mesh with their `batchId`.
    raycast(raycaster, intersects) {
        for (const [batchId, s] of this._slots.entries()) this._castDraw(s, batchId, raycaster, intersects); // glue: marshal
    }
    /// One draw: skipped when hidden, else cast with its hits tagged `batchId`.
    _castDraw(s, batchId, raycaster, intersects) {
        if (!s.visible) return;
        // three.js casts each draw at `matrixWorld · instanceMatrix`, from
        // this mesh's matrixWorld as it stands.
        s.matrixWorld.multiplyMatrices(this.matrixWorld, s.matrix);
        _rcCast(raycaster, s, intersects, false, (h) => { h.object = this; h.batchId = batchId; });
    }
}

/// An attribute kernel set (src/wasm/shim_geometry.rs), one per array type.
const _attrKernelSet = (transform, normalize, gather, packed, values, scatter, expand) => ({ transform, normalize, gather, packed, values, scatter, expand });
const _K_F32 = _attrKernelSet(shimAttrTransformF32, shimAttrNormalizeF32, shimAttrGatherF32, shimAttrPackedF32, shimAttrValuesF32, shimAttrScatterF32, shimAttrExpandF32);
const _K_F64 = _attrKernelSet(shimAttrTransformF64, shimAttrNormalizeF64, shimAttrGatherF64, shimAttrPackedF64, shimAttrValuesF64, shimAttrScatterF64, shimAttrExpandF64);
const _K_I8 = _attrKernelSet(shimAttrTransformI8, shimAttrNormalizeI8, shimAttrGatherI8, shimAttrPackedI8, shimAttrValuesI8, shimAttrScatterI8, shimAttrExpandI8);
const _K_U8 = _attrKernelSet(shimAttrTransformU8, shimAttrNormalizeU8, shimAttrGatherU8, shimAttrPackedU8, shimAttrValuesU8, shimAttrScatterU8, shimAttrExpandU8);
const _K_I16 = _attrKernelSet(shimAttrTransformI16, shimAttrNormalizeI16, shimAttrGatherI16, shimAttrPackedI16, shimAttrValuesI16, shimAttrScatterI16, shimAttrExpandI16);
const _K_U16 = _attrKernelSet(shimAttrTransformU16, shimAttrNormalizeU16, shimAttrGatherU16, shimAttrPackedU16, shimAttrValuesU16, shimAttrScatterU16, shimAttrExpandU16);
const _K_I32 = _attrKernelSet(shimAttrTransformI32, shimAttrNormalizeI32, shimAttrGatherI32, shimAttrPackedI32, shimAttrValuesI32, shimAttrScatterI32, shimAttrExpandI32);
const _K_U32 = _attrKernelSet(shimAttrTransformU32, shimAttrNormalizeU32, shimAttrGatherU32, shimAttrPackedU32, shimAttrValuesU32, shimAttrScatterU32, shimAttrExpandU32);
/// Per typed-array constructor: its `ArrayKind` code (src/three_shim/geometry.rs)
/// and its kernels. A Uint8ClampedArray goes through the Uint8 kernels; the
/// kind code tells them to clamp.
const _ARRAY_KINDS = new Map([
    [Float32Array, [0, _K_F32]], [Float64Array, [1, _K_F64]], [Int8Array, [2, _K_I8]], [Uint8Array, [3, _K_U8]],
    [Uint8ClampedArray, [4, _K_U8]], [Int16Array, [5, _K_I16]], [Uint16Array, [6, _K_U16]], [Int32Array, [7, _K_I32]],
    [Uint32Array, [8, _K_U32]],
]);
/// `array`'s kind code; one the kernels refuse when it is no typed array.
function _arrayKind(array) { return _ARRAY_KINDS.get(array?.constructor)?.[0] ?? 255; }
/// An attribute's kind code: `Half` (9) for a Float16BufferAttribute.
function _attrKind(attr) { return attr._half ? 9 : _arrayKind(attr.array); }
function _attrKernels(attr) { return _ARRAY_KINDS.get(attr.array.constructor)[1]; }
/// The layout arguments every attribute kernel takes after the array: item
/// size, stride, offset, count, normalized, kind.
function _attrLayout(attr) {
    return attr.isInterleavedBufferAttribute
        ? [attr.itemSize, attr.data.stride, attr.offset, attr.data.count, !!attr.normalized, _attrKind(attr)]
        : [attr.itemSize, attr.itemSize, 0, attr.count, !!attr.normalized, _attrKind(attr)];
}
/// A stored element as three.js's `getX` returns it, and back.
/// Past the array's end three.js reads `undefined`: a float array returns it
/// as is, an integer one divides it into NaN, `fromHalfFloat` bit-ops it to 0.
function _attrGet(attr, raw) {
    if (!(attr.normalized || attr._half)) return raw;
    const kind = _attrKind(attr);
    if (raw === undefined && kind !== 9) return kind <= 1 ? undefined : NaN;
    return shimAttrDecode(raw ?? 0, kind, !!attr.normalized);
}
function _attrPut(attr, v) { return attr.normalized || attr._half ? shimAttrEncode(v, _attrKind(attr), !!attr.normalized) : v; }
/// three.js's `applyMatrix3` (op 0), `applyMatrix4` (1), `applyNormalMatrix`
/// (2), `transformDirection` (3), on any attribute.
function _attrTransform(attr, m, op) {
    _elementsPut(_shimScratch(), 0, m.elements, m.elements.length);
    _attrKernels(attr).transform(attr.array, ..._attrLayout(attr), op);
    return attr;
}
/// The values as three.js's accessors read them, packed, as a Float64Array.
function _attrValues(attr) { return _attrKernels(attr).values(attr.array, ..._attrLayout(attr)); }
/// `computeVertexNormals` from a position attribute as stored, by its array's
/// constructor (src/wasm/shim_normals.rs; a build without them: none, and the
/// packed path is taken).
const _NORMALS_FROM_ATTRIBUTE = new Map([
    [Float32Array, () => _optional.shimGeomComputeVertexNormalsAttrF32], [Int8Array, () => _optional.shimGeomComputeVertexNormalsAttrI8],
    [Uint8Array, () => _optional.shimGeomComputeVertexNormalsAttrU8], [Uint8ClampedArray, () => _optional.shimGeomComputeVertexNormalsAttrU8],
    [Int16Array, () => _optional.shimGeomComputeVertexNormalsAttrI16], [Uint16Array, () => _optional.shimGeomComputeVertexNormalsAttrU16],
    [Int32Array, () => _optional.shimGeomComputeVertexNormalsAttrI32], [Uint32Array, () => _optional.shimGeomComputeVertexNormalsAttrU32],
]);
/// `f` run on the attribute's values as a packed Float32Array: in place when
/// its array is one, else on a copy written back through the setters.
function _attrUpdate(attr, f) {
    if (!attr.isInterleavedBufferAttribute && !attr.normalized && attr.array instanceof Float32Array) return f(attr.array);
    const packed = _attrKernels(attr).packed(attr.array, ..._attrLayout(attr));
    f(packed);
    _attrKernels(attr).scatter(attr.array, ..._attrLayout(attr), packed);
}

export class BufferAttribute {
    constructor(array, itemSize, normalized = false) {
        // The array is kept as given, as three.js does: a Uint32Array index
        // stays exact past 2^24, where a Float32Array copy would round it.
        // A plain Array becomes a Float32Array.
        const arr = ArrayBuffer.isView(array) ? array : new Float32Array(array ?? []);
        this.isBufferAttribute = true;
        this.name = '';
        this.array = arr;
        this.itemSize = itemSize;
        this.count = shimAttrItemCount(arr.length, itemSize, true);
        this.normalized = normalized === true;
        this.usage = 35044; // StaticDrawUsage
        this.updateRanges = [];
        this.version = 0;
        /// What uses this attribute (geometries, an InstancedMesh), told when
        /// it is flagged `needsUpdate`.
        this._owners = new Set();
    }
    /// The attribute as a wasm `WebBufferAttribute`, made on first use: the
    /// geometry's own wasm build copies the array when it is drawn, so an
    /// eager copy here only doubled every attribute's memory.
    get _w() {
        if (this._wAttr === undefined) {
            // a normalized integer or half-float array as the values it
            // stands for (the Rust kernels of `_attrPacked`), as the
            // geometry upload reads it; a plain one as stored
            const a = this.array && (this.normalized || this._half) ? _attrPacked(this) : this.array;
            this._wAttr = a ? new WebBufferAttribute(a instanceof Float32Array ? a : new Float32Array(a), this.itemSize) : null;
        }
        return this._wAttr;
    }
    set _w(v) { this._wAttr = v; }
    /// three.js `onUpload(callback)`: `callback` runs (with `this` the
    /// attribute) once the array has gone to wasm for drawing. With
    /// `function () { this.array = null; }` the page keeps no copy of a mesh
    /// it will not edit — the wasm build keeps drawing it. Set the array
    /// again (and `needsUpdate`) to change the mesh later.
    onUpload(callback) { this.onUploadCallback = callback; return this; }
    onUploadCallback() {}
    /// three.js: flag edits made in place to `array` — they reach the wasm
    /// objects drawn with it at the next sync.
    set needsUpdate(value) {
        if (value !== true) return;
        this.version = shimNextVersion(this.version);
        for (const owner of this._owners) owner._attributeChanged?.(this); // glue: marshal
    }
    setUsage(value) { this.usage = value; return this; }
    addUpdateRange(start, count) { this.updateRanges.push({ start, count }); }
    clearUpdateRanges() { this.updateRanges.length = 0; }
    copy(source) {
        this.name = source.name;
        this.array = new source.array.constructor(source.array);
        this.itemSize = source.itemSize;
        this.count = source.count;
        this.normalized = source.normalized;
        this.usage = source.usage;
        this._half = source._half;
        return this;
    }
    copyAt(index1, attribute, index2) {
        for (let i = 0, l = this.itemSize; i < l; i++) this.array[index1 * this.itemSize + i] = attribute.array[index2 * attribute.itemSize + i];
        return this;
    }
    copyArray(array) { this.array.set(array); return this; }
    set(value, offset = 0) { this.array.set(value, offset); return this; }
    applyMatrix3(m) { return _attrTransform(this, m, 0); }
    applyMatrix4(m) { return _attrTransform(this, m, 1); }
    applyNormalMatrix(m) { return _attrTransform(this, m, 2); }
    transformDirection(m) { return _attrTransform(this, m, 3); }
    getComponent(index, component) { return _attrGet(this, this.array[index * this.itemSize + component]); }
    setComponent(index, component, value) { this.array[index * this.itemSize + component] = _attrPut(this, value); return this; }
    getX(index) { return this.getComponent(index, 0); }
    getY(index) { return this.getComponent(index, 1); }
    getZ(index) { return this.getComponent(index, 2); }
    getW(index) { return this.getComponent(index, 3); }
    setX(index, x) { return this.setComponent(index, 0, x); }
    setY(index, y) { return this.setComponent(index, 1, y); }
    setZ(index, z) { return this.setComponent(index, 2, z); }
    setW(index, w) { return this.setComponent(index, 3, w); }
    setXY(index, x, y) { return this.setX(index, x).setY(index, y); }
    setXYZ(index, x, y, z) { return this.setXY(index, x, y).setZ(index, z); }
    setXYZW(index, x, y, z, w) { return this.setXYZ(index, x, y, z).setW(index, w); }
    clone() { return new this.constructor(this.array, this.itemSize).copy(this); }
    toJSON() {
        const data = { itemSize: this.itemSize, type: this.array.constructor.name, array: Array.from(this.array), normalized: this.normalized };
        if (this.name !== '') data.name = this.name;
        if (this.usage !== 35044) data.usage = this.usage;
        return data;
    }
    fromBufferAttribute(attr, index) {
        for (let k = 0; k < attr.itemSize; k++) this.array[k] = attr.array[index * attr.itemSize + k];
        return this;
    }
}
/// three.js `geometry.drawRange`, telling its geometry when it changes.
class _DrawRange {
    constructor(geometry) { this._g = geometry; this._start = 0; this._count = Infinity; }
    get start() { return this._start; }
    set start(v) { if (v !== this._start) { this._start = v; this._g._bumpRange(); } }
    get count() { return this._count; }
    set count(v) { if (v !== this._count) { this._count = v; this._g._bumpRange(); } }
    toJSON() { return { start: this._start, count: this._count }; }
}
export class BufferGeometry {
    constructor() {
        this.isBufferGeometry = true;
        this._isUserGeometry = true;
        this.uuid = MathUtils.generateUUID();
        this.name = '';
        this.type = 'BufferGeometry';
        this.attributes = {};
        /// Bumped by every change the wasm build depends on; the meshes, lines
        /// and points drawn with this geometry re-take it at the next sync.
        this._version = 0;
        this._rangeVersion = 0;
        this._drawRange = new _DrawRange(this);
        this._groups = [];
        this._morphAttributes = {};
        this._morphTargetsRelative = false;
        this._boundsTree = null;
        this.boundingBox = null;
        this.boundingSphere = null;
        this.userData = {};
    }
    /// threers extension: upload in the compact vertex layout, 36 bytes a
    /// vertex instead of 64 (positions and UVs stay 32-bit floats, normals
    /// 16-bit, vertex colours and tangents 8-bit; an HDR vertex colour is
    /// clamped to 0..1). Draws the same with every material. For large static
    /// meshes, where GPU memory is what runs out. Default false.
    get compactVertices() { return this._compactVertices ?? false; }
    set compactVertices(v) { v = !!v; if (v !== this.compactVertices) { this._compactVertices = v; this._bump(); } }
    get drawRange() { return this._drawRange; }
    set drawRange(r) { this._drawRange.start = r?.start ?? 0; this._drawRange.count = r?.count ?? Infinity; }
    get groups() { return this._groups; }
    set groups(g) { this._groups = g ?? []; this._bump(); }
    get morphAttributes() { return this._morphAttributes; }
    set morphAttributes(m) { this._morphAttributes = m ?? {}; this._bump(); }
    get morphTargetsRelative() { return this._morphTargetsRelative; }
    set morphTargetsRelative(v) { v = !!v; if (v !== this._morphTargetsRelative) { this._morphTargetsRelative = v; this._bump(); } }
    /// three-mesh-bvh's `boundsTree`: the Rust raycaster walks it.
    get boundsTree() { return this._boundsTree; }
    set boundsTree(t) { if (t !== this._boundsTree) { this._boundsTree = t ?? null; this._bump(); } }
    /// A change the wasm build depends on.
    _bump() {
        this._version = shimNextVersion(this._version);
        _notifyUsers(this, _D_GEOMETRY, (o) => o.geometry === this);
    }
    _bumpRange() {
        this._rangeVersion = shimNextVersion(this._rangeVersion);
        _notifyUsers(this, _D_GEOMETRY, (o) => o.geometry === this);
    }
    /// An attribute was flagged `needsUpdate`.
    _attributeChanged() { this._bump(); }
    /// The wasm geometry nodes are drawn with: attributes, index, groups,
    /// polygons, draw range, morph attributes and BVH. Rebuilt only when
    /// something it reads changed; a draw-range change alone re-ranges the
    /// existing build. Null without positions.
    _wasmGeometry() {
        // Arrays let go after the upload (`onUpload`): the build is the only
        // copy left, so it keeps drawing until the arrays come back.
        const released = this._geom && this._arraysReleased();
        if (!released && !this.attributes.position?.array?.length) return null;
        if (this._geom && (released || this._geomVersion === this._version)) {
            if (this._geomRange !== this._rangeVersion) {
                this._geom.setDrawRange(this._drawRange.start, this._drawRange.count);
                this._geomRange = this._rangeVersion;
            }
            return this._geom;
        }
        // The build this one replaces: its GPU buffers go to each renderer's
        // pool, where this build's upload (about the same size) can take them.
        const superseded = this._geom;
        if (superseded) _forEachRenderer((r) => r.recycleGeometry?.(superseded));
        const g = WebGeometry.shareBufferGeometry(this._syncWasmFromJs());
        const dr = this._drawRange;
        if (dr.start !== 0 || dr.count !== Infinity) g.setDrawRange(dr.start, dr.count);
        for (const name of ['position', 'normal', 'color']) this._uploadMorphList(g, name); // glue: marshal
        if (this._morphTargetsRelative) g.setMorphTargetsRelative(true);
        if (this._boundsTree?._w && typeof g.setBoundsTree === 'function') g.setBoundsTree(this._boundsTree._w);
        this._geom = g;
        this._geomVersion = this._version;
        this._geomRange = this._rangeVersion;
        // three.js `onUpload`: the arrays are in wasm now.
        for (const attr of Object.values(this.attributes)) this._callOnUpload(attr); // glue: marshal
        this._callOnUpload(this._indexAttr);
        return g;
    }
    /// An attribute's `onUpload` callback, when one was set.
    _callOnUpload(attr) {
        if (attr && typeof attr.onUploadCallback === 'function' && attr.onUploadCallback !== BufferAttribute.prototype.onUploadCallback) attr.onUploadCallback.call(attr);
    }
    /// Whether an array was let go after its upload (`onUpload`): a
    /// non-interleaved attribute's or the index's.
    _arraysReleased() {
        const attrs = Object.values(this.attributes);
        const gone = new Uint8Array(attrs.length + 1);
        for (let i = 0; i < attrs.length; i++) gone[i] = attrs[i] && !attrs[i].isInterleavedBufferAttribute && attrs[i].array == null;
        gone[attrs.length] = this._indexAttr && this._indexAttr.array == null;
        return gone.includes(1);
    }
    /// One morph attribute's targets onto the build `g`, packed one after
    /// another (a target of another length as zeros).
    _uploadMorphList(g, name) {
        const list = this._morphAttributes?.[name];
        if (!list?.length) return;
        const packed = list.map(_attrPacked);
        const n = packed[0].length;
        const flat = new Float32Array(n * list.length);
        for (let t = 0, at = 0; t < packed.length; t++, at += n) flat.set(packed[t].length === n ? packed[t] : new Float32Array(n), at); // glue: marshal
        g.setMorphAttributeList(name, flat, list.length, list[0].itemSize || 3);
    }
    _syncWasmFromJs() {
        this._w = new WebBufferGeometry();
        if (this._compactVertices) this._w.setCompactVertices?.(true);
        const uploaded = new Set();
        for (const [name, attr] of Object.entries(this.attributes)) this._uploadAttribute(name, attr, uploaded); // glue: marshal
        // The whole buffer went over, so no range is still pending (three.js
        // clears them after its upload too).
        for (const data of uploaded) data.clearUpdateRanges?.(); // glue: marshal
        const idx = this._indexAttr?.array || this.index?.array;
        if (idx?.length) {
            this._w.setIndex(idx instanceof Uint32Array ? idx : new Uint32Array(idx));
        }
        if (this.groups?.length && this._w.setGroups) {
            this._w.setGroups(new Uint32Array(this.groups.flatMap((g) => [g.start, g.count, g.materialIndex ?? 0])));
        }
        // After the index: wasm drops the grouping on `setIndex`, as here.
        if (this._polygons?.length && this._w.setPolygons) {
            try {
                this._w.setPolygons(this._polygons);
            } catch (e) {
                // Stale against the current triangles (a draw-range or an
                // array edited in place): draw as plain triangles, once warned.
                if (!this._warnedPolygons) {
                    console.warn(`BufferGeometry: ignoring polygons — ${e?.message ?? e}`);
                    this._warnedPolygons = true;
                }
            }
        }
        delete this._geom;
        return this._w;
    }
    /// One attribute onto `this._w`; an interleaved one's buffer into `uploaded`.
    _uploadAttribute(name, attr, uploaded) {
        // Interleaved: this attribute's components out of the shared buffer.
        const a = _attrPacked(attr);
        if (!a?.length) return;
        if (attr.isInterleavedBufferAttribute) uploaded.add(attr.data);
        const arr = a instanceof Float32Array ? a : new Float32Array(a);
        this._w.setAttribute(name, new WebBufferAttribute(arr, attr.itemSize || 3));
        // three.js's skinning attributes, under the names the Rust skinning reads.
        if (name === 'skinIndex') this._w.setAttribute('joint', new WebBufferAttribute(arr, attr.itemSize || 4));
        if (name === 'skinWeight') this._w.setAttribute('weight', new WebBufferAttribute(arr, attr.itemSize || 4));
    }
    setAttribute(name, attr) {
        // A new vertex count is new topology for unindexed geometry, so the
        // polygon grouping goes — the same rule as the Rust BufferGeometry.
        if (name === 'position' && this._polygons && this.attributes.position?.count !== attr?.count) this._polygons = null;
        this.attributes[name] = attr;
        attr?._owners?.add(this);
        this._bump();
        return this;
    }
    getAttribute(name) { return this.attributes[name]; }
    hasAttribute(name) { return this.attributes[name] !== undefined; }
    /// threers extension: group triangles into polygons. `counts[i]` is how
    /// many consecutive triangles (in index order) polygon `i` became — `2`
    /// for a quad. Wireframes (`wireframe: true`, `WireframeGeometry`) then
    /// outline polygons instead of drawing fan diagonals, and `EdgesGeometry`
    /// never emits an edge inside one. Call after `setIndex` and the last
    /// `position` change, both of which drop it. Pass null to remove.
    /// Throws unless every count is ≥ 1 and they sum to the triangle count.
    setPolygons(counts) {
        if (counts == null) { this._polygons = null; return this; }
        const u32 = counts instanceof Uint32Array ? counts : Uint32Array.from(counts);
        shimGeomCheckPolygons(u32, this._triangleCount());
        this._polygons = u32;
        this._warnedPolygons = false;
        return this;
    }
    /// The polygon grouping (`Uint32Array` of triangles per polygon), or null.
    get polygons() { return this._polygons ?? null; }
    /// threers extension: pair adjacent triangles back into quads (Blender's
    /// "Tris to Quads") — for glTF/STL imports, which carry triangles only.
    /// Reorders the index so each quad's two triangles are consecutive and
    /// sets `polygons`; vertices are untouched. Angles in radians (40° each by
    /// default): the most two triangles may fold, and the most any quad
    /// corner may be off 90°. Returns how many quads were formed.
    inferQuads(maxFaceAngle = shimGeomInferQuadsAngle(), maxShapeAngle = maxFaceAngle) {
        const w = this._syncWasmFromJs();
        if (typeof w?.inferQuads !== 'function') return 0;
        const quads = w.inferQuads(maxFaceAngle, maxShapeAngle);
        if (quads > 0) {
            this.setIndex(new Uint32Array(w.getIndexArray()));
            this._polygons = new Uint32Array(w.polygonCounts());
            this._warnedPolygons = false;
        }
        return quads;
    }
    /// threers extension: Catmull–Clark subdivision (three.js shipped this as
    /// the `SubdivisionModifier` addon, Loop and triangles only). `levels`
    /// rounds, 0–6, each multiplying the face count by about 4. Returns a new
    /// indexed BufferGeometry whose faces are all quads, carried as `polygons`
    /// so wireframes, exporters and `polygonIndex` see them, with smooth
    /// `normal`, and `uv`, `color` and other attributes carried per corner
    /// (linear within each face, so UV seams stay seams; `tangent` and skin
    /// data are dropped). The cage is this geometry's polygons — its
    /// triangles where it has none — welded by position. Open borders follow
    /// their own curve; `options.sharpBoundary` (default true) holds their
    /// corners. `options.creases` is a list of `[a, b, sharpness]` edges and
    /// `options.corners` of `[v, sharpness]` (or a bare `v`, sharp), by this
    /// geometry's vertex indices: sharpness 0 is smooth, 10 or more sharp at
    /// every level, between them semi-sharp — a crease of 2 is a tight
    /// fillet, 0.5 a soft one (OpenSubdiv's rules, as Blender's crease 0–1
    /// is sharpness 10·c²). This geometry is untouched.
    subdivide(levels = 1, options = {}) {
        const w = this._syncWasmFromJs();
        if (typeof w?.subdivide !== 'function') {
            throw new Error('BufferGeometry.subdivide: this wasm build has no subdivision');
        }
        const creases = [];
        for (const c of options?.creases ?? []) creases.push(c[0], c[1], c.length > 2 ? c[2] : 10);
        const corners = [];
        for (const c of options?.corners ?? []) {
            if (typeof c === 'number') corners.push(c, 10); else corners.push(c[0], c.length > 1 ? c[1] : 10);
        }
        const sub = w.subdivide(levels, options?.sharpBoundary ?? true, new Float32Array(creases), new Float32Array(corners));
        return _fillFromWasm(new BufferGeometry(), sub);
    }
    _triangleCount() {
        const p = this.attributes.position;
        if (!this._indexAttr?.array && !p?.array) return 0;
        return shimGeomTriangleCount(this._indexAttr?.array?.length, p?.array?.length, p?.itemSize);
    }
    setIndex(index) {
        this._polygons = null;
        let u32;
        let indexAttr;
        if (index?.array) {
            const arr = index.array;
            u32 = arr instanceof Uint32Array ? arr : new Uint32Array(arr);
            indexAttr = index;
        } else {
            u32 = index instanceof Uint32Array ? index : new Uint32Array(index);
            indexAttr = new BufferAttribute(u32, 1);
        }
        this._indexAttr = indexAttr;
        indexAttr?._owners?.add(this);
        this._bump();
        return this;
    }
    setDrawRange(start, count) {
        this._drawRange.start = start;
        this._drawRange.count = count;
        return this;
    }
    deleteAttribute(name) {
        delete this.attributes[name];
        this._bump();
        return this;
    }
    /// three.js r165, over the Rust build of this geometry (positions and
    /// position morph targets), in f64 as three.js computes it.
    computeBoundingBox() {
        if (this.boundingBox === null) this.boundingBox = new Box3();
        _computeGeometryBox(this, this.boundingBox);
    }
    computeBoundingSphere() {
        if (this.boundingSphere === null) this.boundingSphere = new Sphere();
        _computeGeometrySphere(this, this.boundingSphere);
    }
    /// three.js `dispose()`: the GPU buffers go now, on every renderer, not
    /// after the renderer's cache retention. The wasm build goes too when the
    /// arrays can make it again; drawn again, the geometry is re-uploaded.
    dispose() {
        this.boundsTree = null;
        this.halfEdges = null;
        this.groupIndices = null;
        // Out of each renderer's cache now; the buffers go to its pool (capped,
        // 64 MiB by default; `renderer.bufferPoolBytes = 0` frees them outright),
        // where the next upload of about their size reuses them.
        const build = this._geom;
        if (build) _forEachRenderer((r) => (r.recycleGeometry ?? r.releaseGeometry)?.call(r, build));
        const rebuildable = this.attributes.position?.array?.length && !this._arraysReleased();
        if (rebuildable) {
            try { build?.free?.(); } catch { /* already freed */ }
            try { if (this._w instanceof WebBufferGeometry) this._w.free(); } catch { /* already freed */ }
            this._geom = null;
            this._w = undefined;
            // the meshes drawing it take the next build at their next sync
            this._bump();
        }
        this.dispatchEvent?.({ type: 'dispose' });
        return this;
    }
    translate(x, y, z) { return this.applyMatrix4(new Matrix4().makeTranslation(x, y, z)); }
    addGroup(start, count, materialIndex = 0) {
        this._groups.push({ start, count, materialIndex });
        this._bump();
        return this;
    }
    clearGroups() { this.groups = []; return this; }
    scale(x, y, z) { return this.applyMatrix4(new Matrix4().makeScale(x, y, z)); }
    rotateX(angle) { return this._applyAxis(angle, 'makeRotationX'); }
    rotateY(angle) { return this._applyAxis(angle, 'makeRotationY'); }
    rotateZ(angle) { return this._applyAxis(angle, 'makeRotationZ'); }
    /// `rotateX/Y/Z`: by the Matrix4 `make` makes of `angle`.
    _applyAxis(angle, make) { return this.applyMatrix4(new Matrix4()[make](angle)); }
    /// three.js r165 `lookAt`: rotated so its +Z faces `vector`.
    lookAt(vector) {
        const o = new Object3D();
        o.lookAt(vector);
        o.updateMatrix();
        return this.applyMatrix4(o.matrix);
    }
    /// three.js r165 `computeVertexNormals` (and `normalizeNormals`), in
    /// src/three_shim/geometry.rs: into the normal attribute, made when
    /// missing, in place when it is a plain Float32Array.
    computeVertexNormals() {
        const position = this.attributes.position;
        if (position === undefined) return this;
        if (this.attributes.normal === undefined) this.setAttribute('normal', new BufferAttribute(new Float32Array(position.count * 3), 3));
        const index = this.index?.array;
        // an interleaved, normalized or half-float position attribute read as
        // stored, its values made and the normals computed in one Rust call
        // (src/wasm/shim_normals.rs), not brought out of wasm and back
        const fromAttr = (position.isInterleavedBufferAttribute || position.normalized || position._half) && _NORMALS_FROM_ATTRIBUTE.get(position.array?.constructor)?.();
        if (fromAttr) {
            _attrUpdate(this.attributes.normal, (normals) => fromAttr(position.array, ..._attrLayout(position), index, normals));
        } else {
            const p = _attrPacked(position);
            const kernel = p instanceof Float64Array ? shimGeomComputeVertexNormalsF64 : shimGeomComputeVertexNormals;
            _attrUpdate(this.attributes.normal, (normals) => kernel(p, position.itemSize, index, normals));
        }
        this.attributes.normal.needsUpdate = true;
        return this;
    }
    normalizeNormals() {
        const normals = this.attributes.normal;
        _attrKernels(normals).normalize(normals.array, ..._attrLayout(normals));
        return this;
    }
    /// three.js r165 `computeTangents`, in src/three_shim/geometry.rs: needs
    /// index, position, normal and uv; makes `tangent` (4 a vertex) if missing.
    computeTangents() {
        const { position, normal, uv } = this.attributes;
        if (this.index === null || position === undefined || normal === undefined || uv === undefined) {
            console.error('THREE.BufferGeometry: .computeTangents() failed. Missing required attributes (index, position, normal or uv)');
            return;
        }
        if (this.attributes.tangent === undefined) this.setAttribute('tangent', new BufferAttribute(new Float32Array(4 * position.count), 4));
        const groups = new Uint32Array(this.groups.flatMap((g) => [g.start, g.count]));
        _attrUpdate(this.attributes.tangent, (tangents) => shimGeomComputeTangents(
            _attrValues(position), _attrValues(normal), _attrValues(uv), this.index.array, groups, tangents));
        this.attributes.tangent.needsUpdate = true;
    }
    /// three.js r165 `setFromPoints`: Vector2s and Vector3s as positions.
    setFromPoints(points) {
        const position = [];
        for (const point of points) position.push(point.x, point.y, point.z || 0);
        return this.setAttribute('position', new Float32BufferAttribute(position, 3));
    }
    /// three.js's `merge(geometry, offset)` (removed in r125): the other
    /// geometry's attributes copied in from vertex `offset` on, as far as fit.
    merge(geometry, offset = 0) {
        for (const key of Object.keys(this.attributes)) this._mergeAttribute(this.attributes[key], geometry.attributes[key], offset); // glue: marshal
        return this;
    }
    /// `merge`'s copy of one attribute, `b` (if the other geometry has it)
    /// into `a` from vertex `offset` on.
    _mergeAttribute(a, b, offset) {
        if (b === undefined) return;
        const n = shimGeomMergeLength(a.array.length, b.array.length, b.itemSize, offset);
        a.array.subarray(b.itemSize * offset).set(b.array.subarray(0, n));
        a.needsUpdate = true;
    }
    /// three.js r165 `BufferGeometry.applyMatrix4`, in place on the
    /// attributes whatever their storage: position by the matrix, normal by
    /// its normal matrix, tangent as a direction; bounds recomputed if set.
    _applyMatrixInPlace(matrix) {
        const { position, normal, tangent } = this.attributes;
        if (position !== undefined) {
            position.applyMatrix4(matrix);
            position.needsUpdate = true;
        }
        if (normal !== undefined) {
            normal.applyNormalMatrix(new Matrix3().getNormalMatrix(matrix));
            normal.needsUpdate = true;
        }
        if (tangent !== undefined) {
            tangent.transformDirection(matrix);
            tangent.needsUpdate = true;
        }
        this._bump();
        if (this.boundingBox !== null) this.computeBoundingBox();
        if (this.boundingSphere !== null) this.computeBoundingSphere();
        return this;
    }
    /// A Matrix4, or its 16 elements.
    applyMatrix4(m) { return this._applyMatrixInPlace(m.isMatrix4 ? m : new Matrix4().fromArray(m.elements ?? m)); }
    applyQuaternion(q) {
        const m = new Matrix4().makeRotationFromQuaternion(q);
        return this.applyMatrix4(m);
    }
    /// three.js r165 `center`: translated so its bounding box is centred on
    /// the origin.
    center() {
        if (this.attributes.position === undefined) return this;
        this.computeBoundingBox();
        const offset = this.boundingBox.getCenter(new Vector3()).negate();
        return this.translate(offset.x, offset.y, offset.z);
    }
    /// three.js r165 `toNonIndexed`: every attribute and morph attribute
    /// expanded per index, `morphTargetsRelative` and the groups kept (they
    /// count indices, which are now vertices).
    toNonIndexed() {
        const idx = this.index?.array;
        if (!idx) return this;
        const expand = (src) => {
            const out = _attrKernels(src).expand(src.array, ..._attrLayout(src), idx);
            const attr = new BufferAttribute(out instanceof src.array.constructor ? out : new src.array.constructor(out), src.itemSize, src.normalized);
            attr._half = src._half;
            return attr;
        };
        const out = new BufferGeometry();
        for (const name of Object.keys(this.attributes)) out.setAttribute(name, expand(this.attributes[name])); // glue: marshal
        for (const name of Object.keys(this.morphAttributes ?? {})) {
            out.morphAttributes[name] = this.morphAttributes[name].map(expand);
        }
        out.morphTargetsRelative = this.morphTargetsRelative;
        const groups = [];
        for (const g of this.groups ?? []) groups.push({ start: g.start, count: g.count, materialIndex: g.materialIndex });
        out.groups = groups;
        // Unindexing keeps triangle order, so the grouping still holds.
        if (this._polygons) out._polygons = new Uint32Array(this._polygons);
        return out;
    }
    toJSON() {
        const out = { metadata: { version: 4.6, type: 'BufferGeometry', generator: 'threers' }, type: 'BufferGeometry', uuid: this.uuid || MathUtils.generateUUID() };
        const data = { attributes: {} };
        for (const name of Object.keys(this.attributes)) {
            const a = this.attributes[name];
            // Interleaved: de-interleaved, as three.js's `toJSON()` without
            // a shared `data` writes it.
            data.attributes[name] = a.isInterleavedBufferAttribute ? a.toJSON()
                : { itemSize: a.itemSize, type: a.array.constructor.name, array: Array.from(a.array), normalized: !!a.normalized };
        }
        if (this.index) {
            data.index = { type: this.index.array.constructor.name, array: Array.from(this.index.array) };
        }
        out.data = data;
        return out;
    }
    get index() {
        // Surface a three.js-shaped { array } accessor so user code that reads
        // geometry.index.array works. The wasm geometry stores indices but we
        // also mirror them on the JS attribute when set via `setIndex`.
        return this._indexAttr || null;
    }
    clone() { return new BufferGeometry().copy(this); }
    /// three.js `copy`: attributes, index, groups, draw range, morph
    /// attributes (and the polygon grouping).
    copy(other) {
        for (const name of Object.keys(other.attributes)) this.setAttribute(name, this._copyOf(other.attributes[name])); // glue: marshal
        if (other.index) this.setIndex(new Uint32Array(other.index.array));
        const groups = [];
        for (const g of other.groups ?? []) groups.push({ ...g });
        this.groups = groups;
        if (other.drawRange) this.setDrawRange(other.drawRange.start, other.drawRange.count);
        const morph = {};
        for (const [name, list] of Object.entries(other.morphAttributes ?? {})) { // glue: marshal
            morph[name] = [];
            for (const a of list) morph[name].push(this._copyOf(a)); // glue: marshal
        }
        this.morphAttributes = morph;
        this.morphTargetsRelative = !!other.morphTargetsRelative;
        this.compactVertices = !!other._compactVertices;
        this._polygons = other._polygons ? new Uint32Array(other._polygons) : null;
        return this;
    }
    /// `copy`'s copy of an attribute. An interleaved one is cloned
    /// de-interleaved (three.js's `clone()` with no shared `data`).
    _copyOf(src) {
        return src.isInterleavedBufferAttribute ? src.clone() : new BufferAttribute(new src.array.constructor(src.array), src.itemSize);
    }
    // Convert to the WebGeometry that Mesh/etc expect via `geom._w`. Made
    // available as a plain method (not just a getter) so subclasses that
    // copy via Object.assign still find it.
    get _asGeometry() {
        this._syncWasmFromJs();
        this._geom = WebGeometry.fromBufferGeometry(this._w);
        return this._geom;
    }
}

/// threers extension (not in three.js): a quad from four arbitrary corners in
/// winding order, meshed as a bilinear patch — `PlaneGeometry` for corners
/// that need not form an axis-aligned rectangle. `corners` is four `Vector3`s
/// (or `[x, y, z]` arrays), or twelve numbers. Corners 0..3 get UVs (0,0),
/// (1,0), (1,1), (0,1); passing a plane's corners counter-clockwise from
/// bottom-left reproduces `PlaneGeometry`. Each grid cell is one polygon, so a
/// wireframe draws the cell outlines and not their diagonals.
export class QuadGeometry extends BufferGeometry {
    constructor(corners, widthSegments = 1, heightSegments = 1) {
        super();
        // Numbers, `[x, y, z]` arrays or Vector3s, flattened.
        const flat = [];
        for (const c of corners ?? shimGeomQuadCorners()) {
            flat.push(...(Number.isFinite(c) ? [c] : Array.isArray(c) || ArrayBuffer.isView(c) ? [c[0], c[1], c[2]] : [c.x, c.y, c.z]));
        }
        const ws = shimGeomSegments(widthSegments);
        const hs = shimGeomSegments(heightSegments);
        _fillFromWasm(this, WebGeometry.quad(new Float32Array(flat), ws, hs));
        this.type = 'QuadGeometry';
        this.parameters = { corners: flat, widthSegments: ws, heightSegments: hs };
    }
}

/// Copy a geometry the Rust side generated into the JS BufferGeometry
/// `target` — every attribute, the index, `groups` and the polygon grouping —
/// so a generator class can be a thin `extends BufferGeometry` wrapper whose
/// buffers three.js code can still read. Takes a `WebGeometry` or a
/// `WebBufferGeometry`; frees the handle it was given. Returns `target`.
function _fillFromWasm(target, wasmGeometry) {
    const bg = typeof wasmGeometry.toBufferGeometry === 'function'
        ? wasmGeometry.toBufferGeometry() : wasmGeometry;
    // Every name has an array: the names are the attributes'.
    for (const name of bg.attributeNames()) { // glue: marshal
        target.setAttribute(name, new BufferAttribute(new Float32Array(bg.getAttributeArray(name)), bg.getAttributeItemSize(name)));
    }
    const index = bg.getIndexArray();
    if (index?.length) target.setIndex(new Uint32Array(index));
    // `start, count, materialIndex` triples.
    const groups = bg.groupsArray();
    const list = [];
    for (let i = 0; i < groups.length; i += 3) list.push({ start: groups[i], count: groups[i + 1], materialIndex: groups[i + 2] });
    target.groups = list;
    const counts = bg.polygonCounts();
    if (counts?.length) target._polygons = new Uint32Array(counts);
    if (bg !== wasmGeometry) bg.free?.();
    wasmGeometry.free?.();
    return target;
}

/**
 * threers extension: build a mesh from vertices and triangles, without
 * assembling attribute arrays by hand. A triangle shows from the side its
 * vertices run anticlockwise; `facing`, `ribbon` and `grid` take the side you
 * mean instead, which is the mistake this exists to rule out. Methods chain.
 *
 *     const m = new THREE.MeshBuilder();
 *     const [a, b, c, d] = [[0,0,0],[1,0,0],[1,0,1],[0,0,1]].map(p => m.vertex(...p));
 *     const geometry = m.facing(new THREE.Vector3(0, 1, 0)).quad(a, b, c, d).build();
 */
export class MeshBuilder {
    constructor() { this._w = new WebMeshBuilder(); }
    /** The normal of the vertices to come; `autoNormal()` goes back to the faces'. */
    normal(n, y, z) { const v = _mbXyz(n, y, z); this._w.normal(v[0], v[1], v[2]); return this; }
    autoNormal() { this._w.autoNormal(); return this; }
    uv(u, v) { this._w.uv(u, v); return this; }
    /** The colour of the vertices to come: a Color, a hex number, or r, g, b. */
    color(c, g, b) {
        if (typeof c === 'number' && g === undefined) c = new Color(c);
        if (c && typeof c === 'object') this._w.color(c.r, c.g, c.b); else this._w.color(c, g, b);
        return this;
    }
    /** Turn the triangles to come towards this side (a Vector3 or x, y, z). */
    facing(n, y, z) { const v = _mbXyz(n, y, z); this._w.facing(v[0], v[1], v[2]); return this; }
    asWound() { this._w.asWound(); return this; }
    /** Add a vertex (a Vector3 or x, y, z), returning its index. */
    vertex(p, y, z) { const v = _mbXyz(p, y, z); return this._w.vertex(v[0], v[1], v[2]); }
    triangle(a, b, c) { this._w.triangle(a, b, c); return this; }
    quad(a, b, c, d) { this._w.quad(a, b, c, d); return this; }
    /** A strip between two edges (arrays of Vector3), facing `side`. */
    ribbon(left, right, side = new Vector3(0, 1, 0), closed = false) {
        const s = _mbXyz(side);
        this._w.ribbon(_mbPoints(left), _mbPoints(right), s[0], s[1], s[2], closed);
        return this;
    }
    /** A height field over x and z, centred on the origin, facing up. `height`
     *  is `(x, z) => y`, an array of `(columns + 1) * (rows + 1)` heights, or nothing. */
    grid(width, depth, columns = 1, rows = 1, height) {
        this._w.grid(width, depth, columns, rows, Array.isArray(height) ? new Float32Array(height) : height);
        return this;
    }
    /** Copy any geometry in, moved by a Matrix4: many meshes become one draw. */
    append(geometry, matrix) {
        const w = _wasmGeometryOf(geometry);
        if (!w) throw new Error('MeshBuilder.append: that has no geometry to copy');
        this._w.append(w, matrix ? Float32Array.from(matrix.elements ?? matrix) : undefined);
        return this;
    }
    get vertexCount() { return this._w.vertexCount; }
    get triangleCount() { return this._w.triangleCount; }
    /** A BufferGeometry, vertices shared so smooth surfaces shade smooth. */
    build() { return _fillFromWasm(new BufferGeometry(), this._w.build()); }
    /** A BufferGeometry with each triangle shaded flat. */
    buildFlat() { return _fillFromWasm(new BufferGeometry(), this._w.buildFlat()); }
    dispose() { this._w.free(); }
}

/** threers extension: an image's visibility amplitude — what an
 *  interferometer's baselines sample of it (van Cittert–Zernike) — from a
 *  `width × height` row-major array of intensities. The image is centred in
 *  a zero-padded square grid of side `size` (a power of two, at least twice
 *  its larger side, at most 1024) and transformed: `amplitude[v * size + u]`
 *  is `|V| / |V(0)|`, zero frequency at `(size / 2, size / 2)`, and a cell
 *  `k` from there is `k / size` cycles a pixel. */
export function imageVisibility(values, width, height) {
    const amplitude = shimImageVisibility(_f32(values), width, height);
    return { size: shimImageVisibilityGrid(width, height), amplitude };
}

/** threers extension: what is wrong with a geometry, if anything, as
 *  `{ triangles, degenerate, openEdges, flippedEdges, crowdedEdges, isSolid }`. */
export function meshReport(geometry) {
    const w = _wasmGeometryOf(geometry);
    if (!w) throw new Error('meshReport: that has no geometry');
    return _wasmMeshReport(w);
}

function _mbXyz(v, y, z) {
    if (v && typeof v === 'object') return Array.isArray(v) ? v : [v.x, v.y, v.z];
    return [v, y, z];
}
function _mbPoints(points) {
    const out = new Float32Array(points.length * 3);
    for (let i = 0, at = 0; i < points.length; i++, at += 3) out.set(_mbXyz(points[i]).slice(0, 3), at); // glue: marshal
    return out;
}

/** Convert built-in wasm geometry or BufferGeometry to non-indexed BufferGeometry (for CSG). */
export function geometryToBufferGeometry(geometry) {
    if (geometry?.attributes?.position) {
        return geometry.index ? geometry.toNonIndexed() : geometry;
    }
    if (geometry?._w?.toBufferGeometry) {
        const wasm = geometry._w.toBufferGeometry();
        const out = new BufferGeometry();
        const pos = wasm.getAttributeArray('position');
        if (pos) {
            const itemSize = wasm.getAttributeItemSize('position') || 3;
            out.setAttribute('position', new BufferAttribute(new Float32Array(pos), itemSize));
        }
        const normal = wasm.getAttributeArray('normal');
        if (normal) {
            const itemSize = wasm.getAttributeItemSize('normal') || 3;
            out.setAttribute('normal', new BufferAttribute(new Float32Array(normal), itemSize));
        }
        const uv = wasm.getAttributeArray('uv');
        if (uv) {
            const itemSize = wasm.getAttributeItemSize('uv') || 2;
            out.setAttribute('uv', new BufferAttribute(new Float32Array(uv), itemSize));
        }
        const index = wasm.getIndexArray?.();
        if (index?.length) out.setIndex(new Uint32Array(index));
        return out.toNonIndexed();
    }
    throw new Error('geometryToBufferGeometry: unsupported geometry');
}

function _wrapWebTexture(wtex) {
    const t = Object.create(Texture.prototype);
    t._w = wtex;
    t.image = { width: wtex.width(), height: wtex.height() };
    t.magFilter = 1006; t.minFilter = 1008;
    t.wrapS = 1001; t.wrapT = 1001;
    // EXR / equirect sky → six faces (earth-demo starfield cube), each a
    // texture like this one with no faces of its own.
    if (typeof wtex.cubeFaces === 'function') {
        t.cubeFaces = (faceSize = 0) => {
            const out = [];
            for (const face of wtex.cubeFaces(faceSize)) { // glue: marshal
                const f = Object.create(Texture.prototype);
                f._w = face;
                f.image = { width: face.width(), height: face.height() };
                f.magFilter = t.magFilter; f.minFilter = t.minFilter;
                f.wrapS = t.wrapS; f.wrapT = t.wrapT;
                out.push(f);
            }
            return out;
        };
    }
    return t;
}

function _wrapLoaderGeometry(wgeom) {
    return { _w: wgeom, geometry: wgeom };
}

/// three.js r165 `Line`: a vertex strip (`LineSegments` and `LineLoop` below).
/// The node draws the strip expanded into segments in Rust, and the
/// raycaster walks the strip, so a hit's `index` is the strip vertex.
export class Line extends Object3D {
    constructor(geometry = new BufferGeometry(), material = new LineBasicMaterial()) {
        super();
        this.isLine = true;
        this.type = 'Line';
        this._geometry = geometry;
        this._material = material;
    }
    get geometry() { return this._geometry; }
    set geometry(g) { if (g !== this._geometry) { this._geometry = g; this._dirty(_D_GEOMETRY); } }
    get material() { return this._material; }
    set material(m) { this._material = m; this._dirty(_D_MATERIAL); }
    /// three.js: the distance along the strip to each vertex, as `lineDistance`.
    computeLineDistances() {
        const pos = this.geometry.attributes?.position;
        if (!pos) return this;
        _setLineDistances(this, shimLineDistances(Float64Array.from(_attrPacked(pos)), pos.count));
        return this;
    }
    copy(source, recursive) {
        super.copy(source, recursive);
        this.material = Array.isArray(source.material) ? source.material.slice() : source.material;
        this.geometry = source.geometry;
        return this;
    }
    raycast(raycaster, intersects) { _rcCast(raycaster, this, intersects); }
    /// 0 segments, 1 strip, 2 loop (`WebScene.createLine`).
    _lineMode() { return 1; }
    _mirrorKind() { return _wasmGeometryOf(this.geometry) ? `line:${this._lineMode()}` : 'group'; }
    _mirrorCreate(w) {
        const g = _wasmGeometryOf(this.geometry);
        if (!g) return w.createGroup(false);
        return w.createLine(g, _wasmMaterialOf(this.material), this._lineMode());
    }
    _mirrorContent(w, h, flags, m) {
        if (m.kind === 'group') return;
        if (flags & _D_GEOMETRY) {
            const key = _geometryKey(this.geometry);
            const g = _wasmGeometryOf(this.geometry);
            if (g && m.geometry !== key) { w.setNodeGeometry(h, g, this._lineMode()); m.geometry = key; }
            _useBy(this.geometry, this);
        }
        if (flags & _D_MATERIAL) _mirrorMaterials(w, h, this.material, this);
    }
}
/// `lineDistance` on a line's geometry, and — for the dashed material, which
/// reads it from there — as the first uv coordinate.
function _setLineDistances(line, d) {
    const geom = line.geometry;
    geom.setAttribute('lineDistance', new BufferAttribute(d, 1));
    if (line.material?._isLineDashed) {
        const uvs = new Float32Array(d.length * 2);
        for (let i = 0; i < d.length; i++) uvs[i * 2] = d[i];
        geom.setAttribute('uv', new BufferAttribute(uvs, 2));
    }
}
/// three.js `LineSegments`: vertex pairs.
export class LineSegments extends Line {
    constructor(geometry, material) {
        super(geometry, material);
        this.isLineSegments = true;
        this.type = 'LineSegments';
    }
    /// three.js: each segment's distances start from the previous segment's end.
    computeLineDistances() {
        const pos = this.geometry.attributes?.position;
        if (!pos) return this;
        _setLineDistances(this, shimLineSegmentDistances(Float64Array.from(_attrPacked(pos)), pos.count));
        return this;
    }
    _lineMode() { return 0; }
}
/// three.js `LineLoop`: a closed strip.
export class LineLoop extends Line {
    constructor(geometry, material) {
        super(geometry, material);
        this.isLineLoop = true;
        this.type = 'LineLoop';
    }
    _lineMode() { return 2; }
}
/// three.js `Points`: each vertex a point.
export class Points extends Object3D {
    constructor(geometry = new BufferGeometry(), material = new PointsMaterial()) {
        super();
        this.isPoints = true;
        this.type = 'Points';
        this._geometry = geometry;
        this._material = material;
    }
    get geometry() { return this._geometry; }
    set geometry(g) { if (g !== this._geometry) { this._geometry = g; this._dirty(_D_GEOMETRY); } }
    get material() { return this._material; }
    set material(m) { this._material = m; this._dirty(_D_MATERIAL); }
    copy(source, recursive) {
        super.copy(source, recursive);
        this.material = Array.isArray(source.material) ? source.material.slice() : source.material;
        this.geometry = source.geometry;
        return this;
    }
    raycast(raycaster, intersects) { _rcCast(raycaster, this, intersects); }
    _mirrorKind() { return _wasmGeometryOf(this.geometry) ? 'points' : 'group'; }
    _mirrorCreate(w) {
        const g = _wasmGeometryOf(this.geometry);
        if (!g) return w.createGroup(false);
        return w.createPoints(g, _wasmMaterialOf(this.material));
    }
    _mirrorContent(w, h, flags, m) {
        if (m.kind === 'group') return;
        if (flags & _D_GEOMETRY) {
            const key = _geometryKey(this.geometry);
            const g = _wasmGeometryOf(this.geometry);
            if (g && m.geometry !== key) { w.setNodeGeometry(h, g, undefined); m.geometry = key; }
            _useBy(this.geometry, this);
        }
        if (flags & _D_MATERIAL) _mirrorMaterials(w, h, this.material, this);
    }
}

// ---- Lights ----
/// A light's shadow: three.js's `light.shadow` — `camera` (the shadow
/// frustum), `mapSize`, `bias`, `normalBias`, `radius` — kept on the wasm
/// light, which the node is re-sent with whenever the frustum changes (and,
/// for `mapSize`, `bias`, `normalBias` and `radius`, polled in `_lightState`).
function _makeLightShadow(light) {
    // The frustum's planes and the shadow's numbers start at
    // `three_shim::lights`'s defaults.
    const store = shimShadowCameraDefaults();
    const sync = () => {
        light?._w?.setShadowCamera?.(store.left, store.right, store.top, store.bottom, store.near, store.far);
        light?._dirty?.(_D_DATA);
    };
    const camera = {};
    for (const key of Object.keys(store)) { // glue: marshal
        Object.defineProperty(camera, key, {
            get() { return store[key]; },
            set(v) { store[key] = v; sync(); },
            enumerable: true,
            configurable: true,
        });
    }
    const d = shimShadowDefaults();
    const mapSize = { width: d.mapSize, height: d.mapSize, set(w, h) { this.width = w; this.height = h; } };
    // `fitView` is this renderer's, not three.js's: > 0 fits a directional
    // light's single shadow map to the camera out to that many world units,
    // instead of the fixed box around the origin.
    return { camera, mapSize, bias: d.bias, normalBias: d.normalBias, radius: d.radius, fitView: d.fitView, _sync: sync };
}
/// three.js r165 `Light`: `color` and `intensity` on an Object3D. The wasm
/// light (`_w`) is the node's light; its parameters are compared at each sync.
export class Light extends Object3D {
    constructor(color, intensity = 1) {
        super();
        this.isLight = true;
        this._isLight = true;
        this.type = 'Light';
        this.color = new Color(color);
        this._intensity = intensity;
    }
    get intensity() { return this._intensity; }
    set intensity(v) { this._intensity = Number(v); this._dirty(_D_DATA); }
    get castShadow() { return this._castShadow; }
    set castShadow(v) {
        v = !!v;
        if (v === this._castShadow) return;
        this._castShadow = v;
        this._w?.setCastShadow?.(v);
        this.shadow?._sync?.();
        this._dirty(_D_DATA | _D_DRAW);
    }
    dispose() {}
    copy(source, recursive) {
        super.copy(source, recursive);
        this.color.copy(source.color);
        this.intensity = source.intensity;
        return this;
    }
    /// The light's shining direction, for `setDirection`, in the light's own
    /// frame (the renderers carry it by the node's world rotation): toward
    /// `target`'s world position. Null for lights without a target.
    _lightDirection() {
        if (!this.target) return null;
        this.updateWorldMatrix(true, false);
        this.target.updateWorldMatrix(true, false);
        const s = _shimScratch();
        _elementsPut(s, 0, this.matrixWorld.elements, 16);
        _elementsPut(s, 16, this.target.matrixWorld.elements, 16);
        shimLightDirection();
        return [s[0], s[1], s[2]];
    }
    /// What the wasm light is made of, compared at each sync.
    _lightState() {
        const c = this.color, g = this.groundColor;
        return [c.r, c.g, c.b, this.intensity, this.distance ?? 0, this.decay ?? 0, this.angle ?? 0,
            this.penumbra ?? 0, this.width ?? 0, this.height ?? 0, g?.r ?? 0, g?.g ?? 0, g?.b ?? 0,
            ...(this._lightDirection() ?? [0, 0, 0]),
            this.shadow?.bias ?? 0, this.shadow?.normalBias ?? 0, this.shadow?.radius ?? 1,
            this.shadow?.mapSize?.width ?? 0, this.shadow?.mapSize?.height ?? 0, this.shadow?.fitView ?? 0,
            _lightMapKey(this.map)];
    }
    _mirrorKind() { return this._w instanceof WebLight ? 'light' : 'group'; }
    _mirrorCreate(w) { return this._w instanceof WebLight ? w.createLight(this._w) : w.createGroup(false); }
    _mirrorContent(w, h, flags, m) {
        if (!(flags & _D_DATA) || m.kind !== 'light') return;
        const lw = this._w;
        const s = this._lightState();
        lw.setColor?.(_color(this.color));
        lw.setIntensity?.(this.intensity);
        if (this.groundColor) lw.setGroundColor?.(_color(this.groundColor));
        if (this.distance !== undefined) lw.setRange?.(this.distance, this.decay ?? 2);
        if (this.angle !== undefined) lw.setCone?.(this.angle, this.penumbra ?? 0);
        if (this.width !== undefined) lw.setRectSize?.(this.width, this.height);
        const d = this._lightDirection();
        if (d) lw.setDirection?.(d[0], d[1], d[2]);
        if (this.shadow) lw.setShadowParams?.(this.shadow.bias ?? 0, this.shadow.normalBias ?? 0, this.shadow.radius ?? 1, this.shadow.fitView ?? 0);
        if (this.shadow?.mapSize) lw.setShadowMapSize?.(this.shadow.mapSize.width, this.shadow.mapSize.height);
        // three.js `SpotLight.map`: the cookie (gobo) projected through the cone.
        if (this.isSpotLight) {
            const tw = this.map?._w;
            if (tw instanceof WebDataTexture) lw.setMapData?.(tw);
            else if (tw instanceof WebTexture) lw.setMap?.(tw);
            else lw.clearMap?.();
        }
        w.setNodeLight(h, lw);
        m.light = s;
    }
    _mirrorPolled() { return true; }
    _mirrorPoll(w, h, m) {
        super._mirrorPoll(w, h, m);
        if (!_sameNumbers(m.light, this._lightState())) this._dirty(_D_DATA);
    }
}
/// A number that changes when a light's `map` does — another texture, or
/// the same one marked `needsUpdate` — for `_lightState`.
const _lightMapIds = new WeakMap();
function _lightMapKey(t) {
    if (!t) return 0;
    if (!_lightMapIds.has(t)) _lightMapIds.set(t, shimLightMapNextId());
    return shimLightMapKey(_lightMapIds.get(t), t.version);
}
export class AmbientLight extends Light {
    constructor(color = 0xffffff, intensity = 1) {
        super(color, intensity);
        this.isAmbientLight = true;
        this.type = 'AmbientLight';
        this._w = WebLight.ambient(_color(color), intensity);
    }
}
export class DirectionalLight extends Light {
    constructor(color = 0xffffff, intensity = 1) {
        super(color, intensity);
        this.isDirectionalLight = true;
        this.type = 'DirectionalLight';
        this._w = WebLight.directional(_color(color), intensity);
        this.position.copy(Object3D.DEFAULT_UP);
        this.target = new Object3D();
        this.shadow = _makeLightShadow(this);
    }
    copy(source) {
        super.copy(source);
        this.target = source.target.clone();
        return this;
    }
}
export class PointLight extends Light {
    constructor(color = 0xffffff, intensity = 1, distance = 0, decay = 2) {
        super(color, intensity);
        this.isPointLight = true;
        this.type = 'PointLight';
        this._w = WebLight.point(_color(color), intensity, distance, decay);
        this.distance = distance;
        this.decay = decay;
        this.shadow = _makeLightShadow(this);
    }
    get power() { return shimPointLightPower(this.intensity); }
    set power(p) { this.intensity = shimPointLightIntensity(p); }
}
export class SpotLight extends Light {
    constructor(color = 0xffffff, intensity = 1, distance = 0, angle = shimSpotLightDefaultAngle(), penumbra = 0, decay = 2) {
        super(color, intensity);
        this.isSpotLight = true;
        this.type = 'SpotLight';
        this._w = WebLight.spot(_color(color), intensity, distance, angle, penumbra, decay);
        this.position.copy(Object3D.DEFAULT_UP);
        this.target = new Object3D();
        this.distance = distance;
        this.angle = angle;
        this.penumbra = penumbra;
        this.decay = decay;
        this.map = null;
        this.shadow = _makeLightShadow(this);
    }
    get power() { return shimSpotLightPower(this.intensity); }
    set power(p) { this.intensity = shimSpotLightIntensity(p); }
}
export class HemisphereLight extends Light {
    constructor(skyColor = 0xffffff, groundColor = 0xffffff, intensity = 1) {
        super(skyColor, intensity);
        this.isHemisphereLight = true;
        this.type = 'HemisphereLight';
        this._w = WebLight.hemisphere(_color(skyColor), _color(groundColor), intensity);
        this.position.copy(Object3D.DEFAULT_UP);
        this.groundColor = new Color(groundColor);
    }
}
export class RectAreaLight extends Light {
    constructor(color = 0xffffff, intensity = 1, width = 10, height = 10) {
        super(color, intensity);
        this.isRectAreaLight = true;
        this.type = 'RectAreaLight';
        this._w = WebLight.rectArea(_color(color), intensity, width, height);
        this.width = width;
        this.height = height;
    }
    get power() { return shimRectAreaLightPower(this.intensity, this.width, this.height); }
    set power(p) { this.intensity = shimRectAreaLightIntensity(p, this.width, this.height); }
}
// three.js's `RectAreaLightUniformsLib` (`three/addons/lights/`): `init()`
// uploads the area lights' LTC tables before a RectAreaLight can shade. The
// renderer carries those tables already (extracted from three.js r165), so
// `init` has nothing left to do — but three.js code calls it, and a missing
// export would fail the import. `RectAreaLightTexturesLib` is its r166 name.
export const RectAreaLightUniformsLib = { init() {} };
export const RectAreaLightTexturesLib = { init() {} };

// ---- Textures ----
export class Texture {
    constructor(width, height, data) {
        // three.js permits `new Texture()` with no args (the image is filled
        // in later via .image / .needsUpdate). Fall back to a 1×1 white pixel.
        if (width === undefined) {
            this._w = new WebTexture(1, 1, shimTextureWhitePixel());
            this.image = null;
        } else {
            this._w = new WebTexture(width, height, data);
            this.image = { width, height, data };
        }
        this.needsUpdate = false;
        // magFilter, minFilter, wrapS, wrapT, format, type.
        Object.assign(this, shimTextureDefaults());
        this.repeat = new Vector2(1, 1);
        this.offset = new Vector2(0, 0);
        this.center = new Vector2(0, 0);
        this.rotation = 0;
    }
    static solid(r, g, b, a) { const t = Object.create(Texture.prototype); t._w = WebTexture.solid(r, g, b, a); return t; }
}
/// `proto[key]`, a texture's `offset`, `repeat` or `center`: a Vector2, and a
/// plain `{ x, y }` assigned to it becomes one (missing parts `def`).
function _defineUvVector(proto, key, def) {
    const slot = `_${key}`;
    Object.defineProperty(proto, key, {
        get() { return this[slot]; },
        set(v) {
            this[slot] = v instanceof Vector2 ? v
                : new Vector2(v?.x ?? def, v?.y ?? def);
        },
        configurable: true, enumerable: true,
    });
}
// three.js `colorSpace` and `needsUpdate` on a texture: either re-binds it in
// every material slot holding it, so a change made after binding — the usual
// `texture.colorSpace = SRGBColorSpace` right after `loader.load()` — reaches
// the GPU. `version` counts `needsUpdate`, as in three.js.
function _defineTextureState(proto) {
    // `offset`, `repeat` and `center` are Vector2s; a plain `{ x, y }` assigned
    // to one becomes one. Edits in place reach the GPU at the next render
    // (`_syncMaterialTextures`), as three.js reads the matrix every frame.
    _defineUvVector(proto, 'offset', 0);
    _defineUvVector(proto, 'repeat', 1);
    _defineUvVector(proto, 'center', 0);
    // three.js `matrix` (a Matrix3, rebuilt from the above each frame while
    // `matrixAutoUpdate` is on) and `matrixAutoUpdate` (default true).
    Object.defineProperty(proto, 'matrix', {
        get() { return this._matrix ??= new Matrix3(); },
        set(m) { this._matrix = m; },
        configurable: true, enumerable: true,
    });
    Object.defineProperty(proto, 'matrixAutoUpdate', {
        get() { return this._matrixAutoUpdate ?? true; },
        set(v) { this._matrixAutoUpdate = v !== false; },
        configurable: true, enumerable: true,
    });
    // three.js `updateMatrix()`: the matrix from offset, repeat, rotation and
    // center.
    if (!proto.updateMatrix) {
        proto.updateMatrix = function () {
            this.matrix.setUvTransform(this.offset.x, this.offset.y, this.repeat.x, this.repeat.y,
                this.rotation ?? 0, this.center.x, this.center.y);
        };
    }
    // three.js `channel`: which uv set the texture reads (0 `uv`, 1 `uv1`, …).
    Object.defineProperty(proto, 'channel', {
        get() { return this._channel ?? 0; },
        set(v) {
            const next = Number(v) | 0;
            if (next === (this._channel ?? 0)) return;
            this._channel = next;
            this._w?.setChannel?.(next);
            _rebindTexture(this);
        },
        configurable: true, enumerable: true,
    });
        Object.defineProperty(proto, 'colorSpace', {
        get() { return this._colorSpace ?? ''; },
        set(v) {
            const next = v ?? '';
            if (next === this._colorSpace) return;
            this._colorSpace = next;
            _rebindTexture(this);
        },
        configurable: true, enumerable: true,
    });
    Object.defineProperty(proto, 'needsUpdate', {
        get() { return false; },
        set(v) {
            if (v !== true) return;
            this.version = shimTextureNextVersion(this.version);
            // Filter and wrap changes take effect here, as in three.js.
            _syncTextureFilters(this);
            _syncTextureUv(this);
            _rebindTexture(this);
        },
        configurable: true, enumerable: true,
    });
}
// three.js `CubeTexture(images, mapping, wrapS, wrapT, magFilter, minFilter,
// format, type, anisotropy, colorSpace)`: six face images, +X −X +Y −Y +Z −Z,
// uploaded when they are all there — on construction or on `needsUpdate`, as
// `CubeTextureLoader` sets it. (threers's own form, `(size, px, nx, py, ny,
// pz, nz)` with RGBA bytes, still works.)
export class CubeTexture {
    constructor(...args) {
        this.isCubeTexture = true;
        this.flipY = false;
        if (typeof args[0] === 'number') {
            this.images = [];
            this._w = new WebCubeTexture(...args);
            this._colorSpace = 'srgb';
            return;
        }
        this._w = null;
        this.images = args[0] ?? [];
        this._mapping = args[1] ?? shimCubeTextureDefaultMapping();
        this.colorSpace = args[9] ?? '';
        if (this.images.length === 6) this._upload();
    }
    get image() { return this.images; }
    set image(v) { this.images = v; }
    /// three.js `CubeReflectionMapping` (301) or `CubeRefractionMapping` (302).
    get mapping() { return this._mapping ?? shimCubeTextureDefaultMapping(); }
    set mapping(v) {
        this._mapping = v;
        this._w?.setRefraction?.(shimCubeTextureIsRefraction(v));
        _rebindTexture(this);
    }
    get colorSpace() { return this._colorSpace ?? ''; }
    set colorSpace(v) {
        if ((v ?? '') === this._colorSpace) return;
        this._colorSpace = v ?? '';
        this._w?.setSrgb?.(this._colorSpace === 'srgb');
        _rebindTexture(this);
    }
    get needsUpdate() { return false; }
    set needsUpdate(v) {
        if (v !== true) return;
        this.version = shimTextureNextVersion(this.version);
        this._upload();
        _rebindTexture(this);
    }
    /// three.js `clone()`: the same images and settings, uploaded on its own.
    clone() {
        const t = new CubeTexture(this.images.slice(), this.mapping);
        t.colorSpace = this.colorSpace;
        if (this.images.length !== 6 && this._w) t._w = this._w;
        return t;
    }
    /// The six images' pixels, each drawn through a 2D canvas, into a wasm
    /// cube (square faces, all the size of the first).
    _upload() {
        const imgs = this.images;
        if (!Array.isArray(imgs)) return;
        // Six images, all there; the size, and which faces are raw RGBA at
        // it and which are drawn through a canvas, decided in Rust.
        const present = new Uint8Array(imgs.length), hasData = new Uint8Array(imgs.length);
        const widths = new Float64Array(imgs.length);
        for (let i = 0; i < imgs.length; i++) {
            present[i] = !!imgs[i];
            hasData[i] = !!imgs[i]?.data;
            widths[i] = imgs[i]?.width ?? NaN;
        }
        if (!shimCubeFacesReady(present)) return;
        const size = shimCubeFaceSize(imgs[0].width, imgs[0].naturalWidth);
        const faces = new Array(imgs.length);
        for (const i of shimCubeFaceRawSlots(hasData, widths, size)) faces[i] = new Uint8Array(imgs[i].data.buffer ?? imgs[i].data);
        for (const i of shimCubeFaceDrawnSlots(hasData, widths, size)) { // glue: marshal
            const c = typeof OffscreenCanvas !== 'undefined'
                ? new OffscreenCanvas(size, size)
                : Object.assign(document.createElement('canvas'), { width: size, height: size });
            const ctx = c.getContext('2d');
            ctx.drawImage(imgs[i], 0, 0, size, size);
            faces[i] = new Uint8Array(ctx.getImageData(0, 0, size, size).data.buffer);
        }
        this._w = new WebCubeTexture(size, ...faces);
        this._w.setSrgb?.(this.colorSpace === 'srgb');
        this._w.setFilters?.(this.magFilter ?? 1006, this.minFilter ?? 1008);
        this._w.setRefraction?.(shimCubeTextureIsRefraction(this.mapping));
    }
}
export class DataTexture {
    constructor(...args) {
        // three.js: (data, width, height, format?, type?)
        // threers earth demo: (data, width, height, 'srgb') for colour maps
        // legacy:   (width, height, data)
        let data, width, height, colourSpace;
        if (typeof args[0] === 'number') {
            [width, height, data] = args;
        } else {
            [data, width, height, colourSpace] = args;
        }
        // three.js's `type`: RGBA half floats (`Uint16Array`) or floats
        // (`Float32Array`), linear HDR, kept as half floats on the GPU.
        const type = args[4];
        const hdr = (type === HalfFloatType && data instanceof Uint16Array)
            || (type === FloatType && data instanceof Float32Array);
        const u8 = hdr ? null : (() => {
            // Always copy into a tight buffer. ImageData / worker views onto
            // pooled ArrayBuffers scramble uploads if we pass .buffer raw.
            if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice();
            if (data instanceof ArrayBuffer) return new Uint8Array(data).slice();
            return new Uint8Array(data);
        })();
        if (hdr) {
            this._w = type === HalfFloatType
                ? WebDataTexture.newHalfFloat(width, height, data)
                : WebDataTexture.newFloat(width, height, data);
        } else {
            this._w = colourSpace === 'srgb'
                ? WebDataTexture.newSrgb(width, height, u8)
                : new WebDataTexture(width, height, u8);
        }
        this.image = { data: hdr ? data : u8, width, height };
        this.needsUpdate = false;
        this.magFilter = 1006; this.minFilter = 1008;
        this.wrapS = 1001; this.wrapT = 1001;
        this.format = 1023; this.type = hdr ? type : 1009;
        this.colorSpace = colourSpace === 'srgb' ? 'srgb' : '';
        this.center = new Vector2(0, 0);
        this.rotation = 0;
        this.offset = new Vector2(0, 0);
        this.repeat = new Vector2(1, 1);
        this._syncFilters();
    }
    _syncFilters() {
        _syncTextureFilters(this);
    }
    _syncUv() {
        if (_syncTextureUv(this)) _rebindTexture(this);
    }
    /** Second handle on the same pixels with its own UV sub-rect (atlas view). */
    view(ox, oy, rx, ry) {
        if (!this._w || typeof this._w.view !== 'function') {
            throw new Error('DataTexture.view: underlying WebDataTexture.view is missing');
        }
        const t = Object.create(DataTexture.prototype);
        t._w = this._w.view(ox, oy, rx, ry);
        t.image = this.image;
        t.needsUpdate = false;
        t.magFilter = this.magFilter; t.minFilter = this.minFilter;
        t.wrapS = this.wrapS; t.wrapT = this.wrapT;
        t.format = this.format; t.type = this.type;
        t.colorSpace = this.colorSpace;
        t.offset = new Vector2(ox, oy);
        t.repeat = new Vector2(rx, ry);
        t.center = new Vector2(0, 0);
        t.rotation = 0;
        t._syncFilters = DataTexture.prototype._syncFilters;
        t._syncUv = DataTexture.prototype._syncUv;
        return t;
    }
}

// CanvasTexture — reads pixels from a 2D canvas / OffscreenCanvas into a
// DataTexture. Mirrors three.js's CanvasTexture; supports `needsUpdate` to
// re-upload after the source canvas changes.
export class CanvasTexture {
    constructor(canvas) {
        this.image = canvas;
        // magFilter, minFilter, wrapS, wrapT, format, type.
        Object.assign(this, shimTextureDefaults());
        // Canvas pixels arrive top row first; `flipY` (three.js's default
        // for an image) reads them the right way up — see `_textureUvRows`.
        this.flipY = true;
        this._topRowFirst = true;
        this.offset = new Vector2(0, 0);
        this.repeat = new Vector2(1, 1);
        this.center = new Vector2(0, 0);
        this.rotation = 0;
        this._upload();
        this.needsUpdate = false;
    }
    _syncUv() {
        if (_syncTextureUv(this)) _rebindTexture(this);
    }
    _upload() {
        const c = this.image;
        if (!c) {
            this._w = new WebDataTexture(1, 1, shimTextureWhitePixel());
            this._syncUv();
            return;
        }
        const ctx = c.getContext('2d');
        const w = c.width, h = c.height;
        const data = ctx.getImageData(0, 0, w, h).data;
        const byteLen = data.length;
        if (!this._buf || this._buf.length !== byteLen) {
            this._buf = new Uint8Array(byteLen);
        }
        this._buf.set(data);
        if (this._w && this._lw === w && this._lh === h && this._w.replaceRgba) {
            if (this._w.replaceRgba(this._buf)) {
                return;
            }
        }
        this._w = new WebDataTexture(w, h, this._buf);
        this._lw = w;
        this._lh = h;
        this._syncUv();
        this._syncFilters();
    }
    _syncFilters() {
        _syncTextureFilters(this);
    }
    update() { this._upload(); }
}
_defineTextureState(Texture.prototype);
_defineTextureState(DataTexture.prototype);
_defineTextureState(CanvasTexture.prototype);
// three.js `texture.dispose()`: the GPU copy goes now, on every renderer,
// not after the renderer's cache retention. Drawn again, it is re-uploaded.
for (const proto of [Texture.prototype, DataTexture.prototype, CanvasTexture.prototype]) {
    if (Object.prototype.hasOwnProperty.call(proto, 'dispose')) continue;
    proto.dispose = function () {
        const id = this._w?.textureId;
        if (typeof id === 'number') _forEachRenderer((r) => r.releaseTextureId?.(id));
        this.dispatchEvent?.({ type: 'dispose' });
    };
}
// A CanvasTexture's `needsUpdate` re-reads its canvas first, as three.js
// re-uploads it.
Object.defineProperty(CanvasTexture.prototype, 'needsUpdate', {
    get() { return false; },
    set(v) {
        if (v !== true) return;
        if (this.image) this._upload();
        this.version = (this.version ?? 0) + 1;
        _syncTextureFilters(this);
        _syncTextureUv(this);
        _rebindTexture(this);
    },
    configurable: true, enumerable: true,
});

// ---- Curves (three.js r165, over `src/curves/three.rs`) ----
// Every evaluation runs in Rust, in f64 as three.js computes it: getPoint,
// the arc-length table (`getLengths`, cached with `needsUpdate` exactly as
// three.js caches it), `getUtoTmapping`, `getPointAt`, tangents, Frenet frames
// and CurvePath's walk. These classes keep three.js's properties (`v1`,
// `points`, `closed`, …) and push them to their `WebCurve` before each call.
//
// A subclass that overrides `getPoint` (or `getTangent`) — a user's
// `class MyCurve extends Curve` — runs on a custom `WebCurve` whose Rust
// base-class algorithms call back into that JS method, so getPointAt,
// getSpacedPoints, computeFrenetFrames, TubeGeometry and ExtrudeGeometry's
// `extrudePath` all work on it.
const _CURVE_NATIVE = Symbol('threers.curveNative');
/// `Math.PI * 2`, three.js's default `aEndAngle`, as the double it rounds to.
const _TWO_PI = 6.283185307179586;
const _curveWeakRef = (o) => (typeof WeakRef === 'function' ? new WeakRef(o) : { deref: () => o });
/// A `WebCurve` calling back into `curve.getPoint` (and `getTangent`, when
/// overridden). Held weakly, so the Rust side does not keep the curve alive.
function _customWebCurve(curve, withTangent) {
    const ref = _curveWeakRef(curve);
    const out = new Float64Array(3);
    const write = (p) => {
        if (!p) return false;
        out[0] = p.x; out[1] = p.y; out[2] = p.z ?? 0;
        return true;
    };
    const point = (t) => write(ref.deref()?.getPoint(t));
    const tangent = withTangent ? (t) => write(ref.deref()?.getTangent(t)) : undefined;
    const p0 = curve.getPoint(0);
    const dims = p0?.isVector2 ? 2 : 3;
    return { rs: WebCurve.custom(point, out, tangent, dims, 0, 0), dims };
}
/// three.js's flags, as a custom `WebCurve`'s role (see `CustomRole`).
function _curveRole(c) {
    if (c.isLineCurve || c.isLineCurve3) return [1, 0];
    if (c.isEllipseCurve) return [2, 0];
    if (c.isSplineCurve) return [3, c.points?.length ?? 0];
    return [0, 0];
}
const _foreignCurves = new WeakMap();
/// The `WebCurve` of any curve: a shim `Curve` (synced), or anything else
/// with a `getPoint` — three.js's own curves included — through callbacks.
function _webCurveOf(c) {
    if (c instanceof Curve) return c._curve();
    let e = _foreignCurves.get(c);
    if (!e) {
        e = _customWebCurve(c, typeof c.getTangent === 'function');
        _foreignCurves.set(c, e);
    }
    const [role, n] = _curveRole(c);
    e.rs.setCustomRole(e.dims, role, n);
    e.rs.arcLengthDivisions = c.arcLengthDivisions ?? 200;
    return e.rs;
}
function _curveVec(dims, a, i, target) {
    const v = target ?? (dims === 2 ? new Vector2() : new Vector3());
    return v.isVector2 ? v.set(a[i], a[i + 1]) : v.set(a[i], a[i + 1], a[i + 2]);
}
function _curveVecs(dims, flat) {
    const out = [];
    for (let i = 0; i < flat.length; i += 3) out.push(_curveVec(dims, flat, i));
    return out;
}

export class Curve {
    constructor() {
        this.type = 'Curve';
        this.arcLengthDivisions = 200;
    }
    /// The `WebCurve` with this curve's own parameters (built-in classes).
    _nativeCurve() {
        const rs = this._rs ??= new WebCurve();
        rs.arcLengthDivisions = this.arcLengthDivisions;
        this._syncCurve(rs);
        return rs;
    }
    _syncCurve(_rs) {}
    /// The `WebCurve` the base-class methods run on: the native one, or a
    /// custom one when `getPoint` / `getTangent` are overridden.
    _curve() {
        const gp = this.getPoint, gt = this.getTangent;
        if (gp[_CURVE_NATIVE] && gt[_CURVE_NATIVE]) return this._nativeCurve();
        if (!this._rsCustom || this._rsGp !== gp || this._rsGt !== gt) {
            this._rsCustom?.rs.free();
            // Any getTangent but the base class's is called back (a line
            // subclass keeps LineCurve's exact direction).
            this._rsCustom = _customWebCurve(this, gt !== Curve.prototype.getTangent);
            this._rsGp = gp; this._rsGt = gt;
        }
        const { rs, dims } = this._rsCustom;
        const [role, n] = _curveRole(this);
        rs.setCustomRole(dims, role, n);
        rs.arcLengthDivisions = this.arcLengthDivisions;
        return rs;
    }
    /// 2 when this curve's points are `Vector2`s.
    _dims() {
        if (this.getPoint[_CURVE_NATIVE] && this.getTangent[_CURVE_NATIVE]) return this._nativeDims ?? this._nativeCurve().dims;
        this._curve();
        return this._rsCustom.dims;
    }
    _vec(a, target) { return a.length === 0 ? null : _curveVec(this._dims(), a, 0, target); }
    get needsUpdate() { return this._curve().needsUpdate; }
    set needsUpdate(v) { this._curve().needsUpdate = !!v; }
    get cacheArcLengths() { const c = this._curve().cacheArcLengths(); return c && Array.from(c); }
    getPoint() {
        console.warn('THREE.Curve: .getPoint() not implemented.');
        return null;
    }
    getPointAt(u, optionalTarget) { return this._vec(this._curve().getPointAt(u), optionalTarget); }
    getPoints(divisions = 5) { return _curveVecs(this._dims(), this._curve().getPoints(divisions)); }
    getSpacedPoints(divisions = 5) { return _curveVecs(this._dims(), this._curve().getSpacedPoints(divisions)); }
    getLength() { return this._curve().getLength(); }
    getLengths(divisions = this.arcLengthDivisions) { return Array.from(this._curve().getLengths(divisions)); }
    updateArcLengths() { this._curve().updateArcLengths(); }
    getUtoTmapping(u, distance) { return this._curve().getUtoTmapping(u, distance); }
    getTangent(t, optionalTarget) { return this._vec(this._curve().getBaseTangent(t), optionalTarget); }
    getTangentAt(u, optionalTarget) { return this._vec(this._curve().getTangentAt(u), optionalTarget); }
    computeFrenetFrames(segments, closed) {
        // segments + 1 tangents, then as many normals and binormals.
        const v = _curveVecs(3, this._curve().computeFrenetFrames(segments, closed));
        return { tangents: v.slice(0, segments + 1), normals: v.slice(segments + 1, 2 * segments + 2), binormals: v.slice(2 * segments + 2) };
    }
    clone() { return new this.constructor().copy(this); }
    copy(source) {
        this.arcLengthDivisions = source.arcLengthDivisions;
        return this;
    }
    toJSON() {
        return {
            metadata: { version: 4.6, type: 'Curve', generator: 'Curve.toJSON' },
            arcLengthDivisions: this.arcLengthDivisions,
            type: this.type,
        };
    }
    fromJSON(json) {
        this.arcLengthDivisions = json.arcLengthDivisions;
        return this;
    }
}
Curve.prototype.getTangent[_CURVE_NATIVE] = true;

const _xy = (v) => [v.x, v.y];
const _xyz = (v) => [v.x, v.y, v.z];
const _curveVecJSON = {
    toJSON(c, keys, data) { for (const k of keys) data[k] = c[k].toArray(); return data; },
    fromJSON(c, keys, json) {
        for (const k of keys) c[k].fromArray(json[k]); // glue: marshal
        return c;
    },
    copy(c, keys, source) {
        for (const k of keys) c[k].copy(source[k]); // glue: marshal
        return c;
    },
};
/// A curve defined by control vectors (lines and Béziers).
class _VectorCurve extends Curve {
    _syncCurve(rs) {
        const flat = this._nativeDims === 2 ? this._keys.flatMap((k) => _xy(this[k])) : this._keys.flatMap((k) => _xyz(this[k]));
        rs[this._setter](flat);
    }
    getPoint(t, optionalTarget) { return _curveVec(this._nativeDims, this._nativeCurve().getPoint(t), 0, optionalTarget); }
    copy(source) { super.copy(source); return _curveVecJSON.copy(this, this._keys, source); }
    toJSON() { return _curveVecJSON.toJSON(this, this._keys, super.toJSON()); }
    fromJSON(json) { super.fromJSON(json); return _curveVecJSON.fromJSON(this, this._keys, json); }
}
_VectorCurve.prototype.getPoint[_CURVE_NATIVE] = true;
/// LineCurve / LineCurve3: linear in arc length, so `getPointAt` is
/// `getPoint` and the tangent is the direction.
class _LineCurveBase extends _VectorCurve {
    getPointAt(u, optionalTarget) { return this.getPoint(u, optionalTarget); }
    getTangent(_t, optionalTarget) { return _curveVec(this._nativeDims, this._nativeCurve().getTangent(0), 0, optionalTarget); }
    getTangentAt(u, optionalTarget) { return this.getTangent(u, optionalTarget); }
}
_LineCurveBase.prototype.getTangent[_CURVE_NATIVE] = true;

export class LineCurve extends _LineCurveBase {
    constructor(v1 = new Vector2(), v2 = new Vector2()) {
        super();
        this.isLineCurve = true;
        this.type = 'LineCurve';
        this.v1 = v1;
        this.v2 = v2;
    }
}
export class LineCurve3 extends _LineCurveBase {
    constructor(v1 = new Vector3(), v2 = new Vector3()) {
        super();
        this.isLineCurve3 = true;
        this.type = 'LineCurve3';
        this.v1 = v1;
        this.v2 = v2;
    }
}
export class QuadraticBezierCurve extends _VectorCurve {
    constructor(v0 = new Vector2(), v1 = new Vector2(), v2 = new Vector2()) {
        super();
        this.isQuadraticBezierCurve = true;
        this.type = 'QuadraticBezierCurve';
        this.v0 = v0; this.v1 = v1; this.v2 = v2;
    }
}
export class QuadraticBezierCurve3 extends _VectorCurve {
    constructor(v0 = new Vector3(), v1 = new Vector3(), v2 = new Vector3()) {
        super();
        this.isQuadraticBezierCurve3 = true;
        this.type = 'QuadraticBezierCurve3';
        this.v0 = v0; this.v1 = v1; this.v2 = v2;
    }
}
export class CubicBezierCurve extends _VectorCurve {
    constructor(v0 = new Vector2(), v1 = new Vector2(), v2 = new Vector2(), v3 = new Vector2()) {
        super();
        this.isCubicBezierCurve = true;
        this.type = 'CubicBezierCurve';
        this.v0 = v0; this.v1 = v1; this.v2 = v2; this.v3 = v3;
    }
}
export class CubicBezierCurve3 extends _VectorCurve {
    constructor(v0 = new Vector3(), v1 = new Vector3(), v2 = new Vector3(), v3 = new Vector3()) {
        super();
        this.isCubicBezierCurve3 = true;
        this.type = 'CubicBezierCurve3';
        this.v0 = v0; this.v1 = v1; this.v2 = v2; this.v3 = v3;
    }
}
for (const [C, dims, setter, keys] of [
    [LineCurve, 2, 'setLine', ['v1', 'v2']],
    [LineCurve3, 3, 'setLine', ['v1', 'v2']],
    [QuadraticBezierCurve, 2, 'setQuadraticBezier', ['v0', 'v1', 'v2']],
    [QuadraticBezierCurve3, 3, 'setQuadraticBezier', ['v0', 'v1', 'v2']],
    [CubicBezierCurve, 2, 'setCubicBezier', ['v0', 'v1', 'v2', 'v3']],
    [CubicBezierCurve3, 3, 'setCubicBezier', ['v0', 'v1', 'v2', 'v3']],
]) {
    Object.defineProperties(C.prototype, {
        _nativeDims: { value: dims }, _setter: { value: setter }, _keys: { value: keys },
    });
}

/// SplineCurve / CatmullRomCurve3: a list of points.
function _pointsJSON(c, data) {
    data.points = [];
    for (const p of c.points) data.points.push(p.toArray());
    return data;
}
export class SplineCurve extends Curve {
    constructor(points = []) {
        super();
        this.isSplineCurve = true;
        this.type = 'SplineCurve';
        this.points = points;
    }
    get _nativeDims() { return 2; }
    _syncCurve(rs) { rs.setSpline(this.points.flatMap(_xy)); }
    getPoint(t, optionalTarget) { return _curveVec(2, this._nativeCurve().getPoint(t), 0, optionalTarget); }
    copy(source) { super.copy(source); this.points = source.points.map((p) => p.clone()); return this; } // glue: marshal
    toJSON() { return _pointsJSON(this, super.toJSON()); }
    fromJSON(json) { super.fromJSON(json); this.points = json.points.map((p) => new Vector2().fromArray(p)); return this; } // glue: marshal
}
SplineCurve.prototype.getPoint[_CURVE_NATIVE] = true;
export class CatmullRomCurve3 extends Curve {
    constructor(points = [], closed = false, curveType = 'centripetal', tension = 0.5) {
        super();
        this.isCatmullRomCurve3 = true;
        this.type = 'CatmullRomCurve3';
        this.points = points;
        this.closed = closed;
        this.curveType = curveType;
        this.tension = tension;
    }
    get _nativeDims() { return 3; }
    _syncCurve(rs) { rs.setCatmullRom(this.points.flatMap(_xyz), !!this.closed, String(this.curveType), this.tension); }
    getPoint(t, optionalTarget) { return _curveVec(3, this._nativeCurve().getPoint(t), 0, optionalTarget); }
    copy(source) {
        super.copy(source);
        this.points = source.points.map((p) => p.clone()); // glue: marshal
        this.closed = source.closed;
        this.curveType = source.curveType;
        this.tension = source.tension;
        return this;
    }
    toJSON() {
        const data = _pointsJSON(this, super.toJSON());
        data.closed = this.closed;
        data.curveType = this.curveType;
        data.tension = this.tension;
        return data;
    }
    fromJSON(json) {
        super.fromJSON(json);
        this.points = json.points.map((p) => new Vector3().fromArray(p)); // glue: marshal
        this.closed = json.closed;
        this.curveType = json.curveType;
        this.tension = json.tension;
        return this;
    }
}
CatmullRomCurve3.prototype.getPoint[_CURVE_NATIVE] = true;

const _ELLIPSE_KEYS = ['aX', 'aY', 'xRadius', 'yRadius', 'aStartAngle', 'aEndAngle', 'aClockwise', 'aRotation'];
export class EllipseCurve extends Curve {
    constructor(aX = 0, aY = 0, xRadius = 1, yRadius = 1, aStartAngle = 0, aEndAngle = _TWO_PI, aClockwise = false, aRotation = 0) {
        super();
        this.isEllipseCurve = true;
        this.type = 'EllipseCurve';
        this.aX = aX;
        this.aY = aY;
        this.xRadius = xRadius;
        this.yRadius = yRadius;
        this.aStartAngle = aStartAngle;
        this.aEndAngle = aEndAngle;
        this.aClockwise = aClockwise;
        this.aRotation = aRotation;
    }
    get _nativeDims() { return 2; }
    _syncCurve(rs) {
        rs.setEllipse(this.aX, this.aY, this.xRadius, this.yRadius, this.aStartAngle, this.aEndAngle, this.aClockwise === true, this.aRotation);
    }
    getPoint(t, optionalTarget) { return _curveVec(2, this._nativeCurve().getPoint(t), 0, optionalTarget); }
    copy(source) { super.copy(source); for (const k of _ELLIPSE_KEYS) this[k] = source[k]; return this; }
    toJSON() { const data = super.toJSON(); for (const k of _ELLIPSE_KEYS) data[k] = this[k]; return data; }
    fromJSON(json) { super.fromJSON(json); for (const k of _ELLIPSE_KEYS) this[k] = json[k]; return this; }
}
EllipseCurve.prototype.getPoint[_CURVE_NATIVE] = true;
export class ArcCurve extends EllipseCurve {
    constructor(aX, aY, aRadius, aStartAngle, aEndAngle, aClockwise) {
        super(aX, aY, aRadius, aRadius, aStartAngle, aEndAngle, aClockwise);
        this.isArcCurve = true;
        this.type = 'ArcCurve';
    }
}

/// three.js's `Curves` namespace, for `CurvePath.fromJSON`.
const _Curves = {
    ArcCurve, CatmullRomCurve3, CubicBezierCurve, CubicBezierCurve3, EllipseCurve,
    LineCurve, LineCurve3, QuadraticBezierCurve, QuadraticBezierCurve3, SplineCurve,
};
export class CurvePath extends Curve {
    constructor() {
        super();
        this.type = 'CurvePath';
        // A `Path` keeps these in Rust behind accessors.
        if (!('curves' in this)) this.curves = [];
        if (!('autoClose' in this)) this.autoClose = false;
    }
    _syncCurve(rs) {
        rs.setPath(!!this.autoClose);
        for (const c of this.curves) rs.addCurve(_webCurveOf(c)); // glue: marshal
    }
    _dims() {
        if (this.getPoint[_CURVE_NATIVE] && this.getTangent[_CURVE_NATIVE]) {
            const c = this.curves[0];
            return c instanceof Curve ? c._dims() : c?.getPoint?.(0)?.isVector2 ? 2 : 3;
        }
        return super._dims();
    }
    add(curve) { this.curves.push(curve); }
    closePath() {
        // Adds a line curve to the JS list, so it is done here, as three.js does.
        const startPoint = this.curves[0].getPoint(0);
        const endPoint = this.curves[this.curves.length - 1].getPoint(1);
        if (!startPoint.equals(endPoint)) {
            this.curves.push(startPoint.isVector2 === true ? new LineCurve(endPoint, startPoint) : new LineCurve3(endPoint, startPoint));
        }
        return this;
    }
    getPoint(t, optionalTarget) { return this._vec(this._nativeCurve().getPoint(t), optionalTarget); }
    getLength() { return this._nativeCurve().getLength(); }
    updateArcLengths() { this._nativeCurve().updateArcLengths(); }
    getCurveLengths() { return Array.from(this._nativeCurve().getCurveLengths()); }
    getSpacedPoints(divisions = 40) { return _curveVecs(this._dims(), this._nativeCurve().getSpacedPoints(divisions)); }
    getPoints(divisions = 12) { return _curveVecs(this._dims(), this._nativeCurve().getPoints(divisions)); }
    copy(source) {
        super.copy(source);
        this.curves = source.curves.map((c) => c.clone()); // glue: marshal
        this.autoClose = source.autoClose;
        return this;
    }
    toJSON() {
        const data = super.toJSON();
        data.autoClose = this.autoClose;
        data.curves = this.curves.map((c) => c.toJSON()); // glue: marshal
        return data;
    }
    fromJSON(json) {
        super.fromJSON(json);
        this.autoClose = json.autoClose;
        this.curves = [...this.curves, ...json.curves.map((c) => new _Curves[c.type]().fromJSON(c))]; // glue: marshal
        return this;
    }
}
CurvePath.prototype.getPoint[_CURVE_NATIVE] = true;
// ---- Path / Shape / ShapePath (three.js r165, over `src/curves/shapes`) ----
// Sampling, arc length and triangulation all run in Rust, in f64 as three.js
// computes them; these classes hold a `WebShapeCurvePath` and translate
// Vector2 arrays to and from flat Float64Arrays.
function _flat2(points) {
    const out = new Float64Array(points.length * 2);
    for (let i = 0; i < points.length; i++) { out[i * 2] = points[i].x; out[i * 2 + 1] = points[i].y; }
    return out;
}
function _vec2s(flat) {
    const out = [];
    for (let i = 0; i < flat.length; i += 2) out.push(new Vector2(flat[i], flat[i + 1]));
    return out;
}
/// `Path.curves`, read back: Rust names each curve's three.js class and writes
/// it as that class's `toJSON` would (`three_shim::curves::shape_curve_json`).
function _shapeCurveFromData(json) { return new _Curves[json.type]().fromJSON(json); }
/// `CurvePath.add(curve)` for the 2D curve types three.js's Path is made of.
/// The curve type is told from the object's fields in Rust
/// (`three_shim::curves::shape_curve_of`).
function _addShapeCurve(w, c) { w.addCurveObject(c); }
export class Path extends CurvePath {
    constructor(points) {
        super();
        this._w = new WebShapeCurvePath();
        this.type = 'Path';
        this.arcLengthDivisions = 200;
        if (points) this.setFromPoints(points);
    }
    get currentPoint() { return new Vector2(this._w.currentX, this._w.currentY); }
    set currentPoint(v) { this._w.setCurrentPoint(v.x, v.y); }
    get autoClose() { return this._w.autoClose; }
    set autoClose(v) { this._w.autoClose = !!v; }
    /// A snapshot: edit a path through its methods, or assign a new array.
    get curves() {
        const out = [];
        for (let i = 0, n = this._w.curveCount(); i < n; i++) out.push(_shapeCurveFromData(this._w.curveJson(i)));
        return out;
    }
    set curves(list) {
        this._w.clearCurves();
        for (const c of list) _addShapeCurve(this._w, c); // glue: marshal
    }
    add(curve) { _addShapeCurve(this._w, curve); }
    setFromPoints(points) { this._w.setFromPoints(_flat2(points)); return this; }
    moveTo(x, y) { this._w.moveTo(x, y); return this; }
    lineTo(x, y) { this._w.lineTo(x, y); return this; }
    quadraticCurveTo(cx, cy, x, y) { this._w.quadraticCurveTo(cx, cy, x, y); return this; }
    bezierCurveTo(c1x, c1y, c2x, c2y, x, y) { this._w.bezierCurveTo(c1x, c1y, c2x, c2y, x, y); return this; }
    splineThru(pts) { this._w.splineThru(_flat2(pts)); return this; }
    arc(x, y, r, a0, a1, cw) { this._w.arc(x, y, r, a0, a1, !!cw); return this; }
    absarc(x, y, r, a0, a1, cw) { this._w.absarc(x, y, r, a0, a1, !!cw); return this; }
    ellipse(x, y, rx, ry, a0, a1, cw, rot) { this._w.ellipse(x, y, rx, ry, a0, a1, !!cw, rot ?? 0); return this; }
    absellipse(x, y, rx, ry, a0, a1, cw, rot) { this._w.absellipse(x, y, rx, ry, a0, a1, !!cw, rot ?? 0); return this; }
    closePath() { this._w.closePath(); return this; }
    getPoints(divisions = 12) { return _vec2s(this._w.getPoints(divisions)); }
    getSpacedPoints(divisions = 40) { return _vec2s(this._w.getSpacedPoints(divisions)); }
    getLength() { return this._w.getLength(); }
    getCurveLengths() { return Array.from(this._w.getCurveLengths()); }
    getLengths(divisions = this.arcLengthDivisions) { return Array.from(this._w.getLengths(divisions)); }
    updateArcLengths() {}
    getPoint(t, target = new Vector2()) { const p = this._w.getPoint(t); return p ? target.set(p[0], p[1]) : null; }
    getPointAt(u, target = new Vector2()) { const p = this._w.getPointAt(u); return p ? target.set(p[0], p[1]) : null; }
    getTangent(t, target = new Vector2()) { const p = this._w.getTangent(t); return target.set(p[0], p[1]); }
    getTangentAt(u, target = new Vector2()) { const p = this._w.getTangentAt(u); return target.set(p[0], p[1]); }
    copy(source) { this._w = source._w.clone(); this.arcLengthDivisions = source.arcLengthDivisions; return this; }
    clone() { return new this.constructor().copy(this); }
    toJSON() {
        const data = super.toJSON();
        data.currentPoint = this.currentPoint.toArray();
        return data;
    }
    fromJSON(json) {
        super.fromJSON(json);
        this.currentPoint = new Vector2().fromArray(json.currentPoint);
        return this;
    }
}
export class Shape extends Path {
    constructor(points) {
        super(points);
        this.uuid = MathUtils.generateUUID();
        this.type = 'Shape';
        this.holes = [];
    }
    getPointsHoles(divisions) { return this.holes.map((h) => h.getPoints(divisions)); } // glue: marshal
    extractPoints(divisions) {
        return { shape: this.getPoints(divisions), holes: this.getPointsHoles(divisions) };
    }
    copy(source) { super.copy(source); this.holes = (source.holes ?? []).map((h) => h.clone()); return this; } // glue: marshal
    toJSON() {
        const data = super.toJSON();
        data.uuid = this.uuid;
        data.holes = this.holes.map((h) => h.toJSON()); // glue: marshal
        return data;
    }
    fromJSON(json) {
        super.fromJSON(json);
        this.uuid = json.uuid;
        this.holes = json.holes.map((h) => new Path().fromJSON(h)); // glue: marshal
        return this;
    }
}
/// A `WebShapeList` (shapes + holes) as JS Shapes.
function _shapesFromWasmList(list) {
    const out = [];
    for (let i = 0; i < list.length; i++) { // glue: marshal
        const s = new Shape();
        s._w.free();
        s._w = list.outline(i);
        for (let j = 0, n = list.holeCount(i); j < n; j++) { // glue: marshal
            const h = new Path();
            h._w.free();
            h._w = list.hole(i, j);
            s.holes.push(h);
        }
        out.push(s);
    }
    return out;
}
/// JS Shapes (or one Shape) as a `WebShapeList`; a plain point array is
/// taken as an outline. The caller frees it.
function _wasmShapeList(shapes) {
    // A copy the caller frees, of the path or of a path through the points.
    const pathOf = (p) => (p?._w instanceof WebShapeCurvePath ? p._w.clone()
        : WebShapeCurvePath.fromPoints(_flat2(Array.isArray(p) ? p : p.getPoints())));
    const list = new WebShapeList();
    for (const s of (Array.isArray(shapes) ? shapes : [shapes])) { // glue: marshal
        const w = pathOf(s);
        list.addShape(w);
        w.free();
        for (const hole of s.holes ?? []) { // glue: marshal
            const h = pathOf(hole);
            list.addHole(h);
            h.free();
        }
    }
    return list;
}
export class ShapePath {
    constructor() {
        this.type = 'ShapePath';
        this.color = new Color();
        this.subPaths = [];
        this.currentPath = null;
    }
    moveTo(x, y) {
        this.currentPath = new Path();
        this.subPaths.push(this.currentPath);
        this.currentPath.moveTo(x, y);
        return this;
    }
    lineTo(x, y) { this.currentPath.lineTo(x, y); return this; }
    quadraticCurveTo(cx, cy, x, y) { this.currentPath.quadraticCurveTo(cx, cy, x, y); return this; }
    bezierCurveTo(c1x, c1y, c2x, c2y, x, y) { this.currentPath.bezierCurveTo(c1x, c1y, c2x, c2y, x, y); return this; }
    splineThru(pts) { this.currentPath.splineThru(pts); return this; }
    toShapes(isCCW) {
        const subs = new WebShapeList();
        for (const p of this.subPaths) subs.addShape(p._w); // glue: marshal
        const shapes = subs.toShapes(!!isCCW);
        subs.free();
        const out = _shapesFromWasmList(shapes);
        shapes.free();
        return out;
    }
}

// ---- Animation ----
//
// three.js r165's animation system. The mixer, its actions, the property
// mixers and their blending, every interpolant, track and clip operation,
// track-name parsing and node lookup run in Rust (`src/animation/three`,
// bound in `src/wasm/animation.rs`). This is the three.js API over them, and
// the JS objects' side of `PropertyBinding`: three callbacks the Rust mixer
// calls — find a node (in the Rust scene graph, through the mirror), bind a
// property on the JS object three.js code expects to see animated, read a
// property's value — and the store that writes the values a mixer computed
// into the JS objects, once per update, through their own setters (so the
// scene-graph mirror carries them to the Rust nodes at the next sync).
//
// Track and clip data stay in the JS arrays three.js code reads and writes
// (`track.times`, `track.values`); a clip is copied to Rust when an action is
// made from it (and again if its tracks were edited through their methods).

export const LoopOnce = 2200, LoopRepeat = 2201, LoopPingPong = 2202;
export const NormalAnimationBlendMode = 2500, AdditiveAnimationBlendMode = 2501;
export const InterpolateDiscrete = 2300, InterpolateLinear = 2301, InterpolateSmooth = 2302;
export const ZeroCurvatureEnding = 2400, ZeroSlopeEnding = 2401, WrapAroundEnding = 2402;

/// Objects the mixer addresses — roots, nodes found, group members, groups —
/// numbered once each (by Rust).
const _animKeys = new WeakMap();
const _animRefs = new Map();
const _animKeyFinalizer = typeof FinalizationRegistry === 'function'
    ? new FinalizationRegistry((key) => { _animRefs.delete(key); dropAnimationNode(key); })
    : null;
function _animKey(obj) {
    let k = _animKeys.get(obj);
    if (k === undefined) {
        k = animNewNodeKey();
        _animKeys.set(obj, k);
        _animRefs.set(k, new WeakRef(obj));
        _animKeyFinalizer?.register(obj, k);
    }
    return k;
}
function _animObject(key) { return _animRefs.get(key)?.deref(); }
/// A root's number, with its current uuid (what three.js keys caches by).
function _animRootKey(obj) {
    const k = _animKey(obj);
    if (!obj.isAnimationObjectGroup) setAnimationNodeUuid(k, String(obj.uuid));
    return k;
}

/// three.js `PropertyBinding.findNode` for a root that is no Object3D
/// (three.js lets any object with `children` / `skeleton` be a root).
function _animFindPlain(root, nodeName) {
    if (root.skeleton) {
        const bone = root.skeleton.getBoneByName?.(nodeName);
        if (bone !== undefined) return bone;
    }
    // Depth first, pre-order, the first whose name or uuid matches (the
    // walk in Rust).
    const nodes = Array.from(root.children || []);
    const walk = new WebTreeWalk(nodes.length, true);
    try {
        for (let i = walk.next(); i >= 0; i = walk.next()) { // glue: marshal
            const c = nodes[i];
            const kids = Array.from(c.children || []);
            walk.visit(kids.length, true, c.name === nodeName || c.uuid === nodeName);
            nodes.push(...kids);
        }
        return nodes[walk.found] ?? null;
    } finally {
        walk.free();
    }
}

/// Callback: `PropertyBinding.findNode(root, nodeName)` — the root itself, or
/// a node of the Rust scene graph the root is mirrored in.
function _animFindNode(rootKey, nodeName) {
    const root = _animObject(rootKey);
    if (!root) return undefined;
    if (nodeName === undefined || nodeName === '' || nodeName === '.' || nodeName === -1
        || nodeName === root.name || nodeName === root.uuid) return rootKey;
    let found = null;
    if (root instanceof Object3D) {
        root._syncNow();
        const m = root.isScene ? root._m : root._m;
        if (m) {
            const id = m.graph.w.findAnimationNode(m.id, nodeName);
            if (id !== undefined) found = m.graph.objectOf(id) ?? (id === m.graph.rootId ? m.graph.scene : null);
        }
    } else {
        found = _animFindPlain(root, nodeName);
    }
    return found ? _animKey(found) : undefined;
}

/// Bound properties, by the number the Rust side gave each binding.
const _animTargets = new Map();

/// three.js `PropertyBinding.bind()` past `findNode`, on a JS object: the
/// object (`material`, `materials`, `bones`, `map`, any `node[name]`), the
/// property and its binding type and versioning. Returns `{ get, set, width }`
/// or null (unavailable, as three.js reports it).
function _animAccessor(node, objectName, objectIndex, propertyName, propertyIndex, typeName, valueSize, path, nodeName) {
    let targetObject = node;
    if (!targetObject) {
        console.warn('THREE.PropertyBinding: No target node found for track: ' + path + '.');
        return null;
    }
    if (objectName) {
        // Rust picks the properties to follow (`materials`, `bones`, `map`,
        // any `node[objectName]`) from what the node has.
        const n = targetObject;
        const facts = Uint8Array.of(!!n.material, !!n.material?.materials, !!n.skeleton, 'map' in n, !!n.material?.map,
            n[objectName] !== undefined);
        const steps = animObjectPath(String(objectName), facts);
        if (!steps.length) { console.error(animObjectError(String(objectName), facts), path); return null; }
        for (const k of steps) targetObject = targetObject[k];
        // A bone is named by its name; its index is what is bound.
        if (objectName === 'bones') {
            const bone = animFindIndexBy(targetObject, 'name', objectIndex);
            objectIndex = bone >= 0 ? bone : objectIndex;
        }
        if (objectIndex !== undefined) {
            if (targetObject[objectIndex] === undefined) { console.error('THREE.PropertyBinding: Trying to bind to objectIndex of objectName, but is undefined.', path); return null; }
            targetObject = targetObject[objectIndex];
        }
    }
    const nodeProperty = targetObject[propertyName];
    if (nodeProperty === undefined) {
        console.error('THREE.PropertyBinding: Trying to update property for track: ' + nodeName + '.' + propertyName + ' but it wasn\'t found.', targetObject);
        return null;
    }
    // versioning: a material re-reads itself, a node its world matrix
    const t = targetObject;
    const versionKey = animVersionKey(t.needsUpdate !== undefined, t.matrixWorldNeedsUpdate !== undefined);
    const version = versionKey ? () => { t[versionKey] = true; } : null;
    const asBool = typeName === 'bool';
    if (propertyIndex !== undefined) {
        if (propertyName === 'morphTargetInfluences') {
            if (!t.geometry) { console.error('THREE.PropertyBinding: Can not bind to morphTargetInfluences because node does not have a geometry.', path); return null; }
            if (!t.geometry.morphAttributes) { console.error('THREE.PropertyBinding: Can not bind to morphTargetInfluences because node does not have a geometry.morphAttributes.', path); return null; }
            if (t.morphTargetDictionary?.[propertyIndex] !== undefined) propertyIndex = t.morphTargetDictionary[propertyIndex];
        }
        const arr = nodeProperty, idx = propertyIndex;
        return {
            width: 1,
            get: () => arr[idx],
            set: (v, o) => { arr[idx] = asBool ? v[o] !== 0 : v[o]; version?.(); },
        };
    }
    if (nodeProperty.fromArray !== undefined && nodeProperty.toArray !== undefined) {
        const p = nodeProperty;
        // An Euler's fromArray reads from the start of the array (and takes
        // a fourth value as its order); set its angles instead.
        const set = p.isEuler
            ? (v, o) => { p.set(v[o], v[o + 1], v[o + 2]); version?.(); }
            : (v, o) => { p.fromArray(v, o); version?.(); };
        return { width: animCopyCount(valueSize, p.toArray().length), get: () => p.toArray(), set };
    }
    if (Array.isArray(nodeProperty)) {
        const dest = nodeProperty;
        return {
            width: animArrayWidth(dest.length),
            get: () => dest,
            set: (v, o, n) => {
                for (let i = 0, m = animCopyCount(dest.length, n); i !== m; ++i) dest[i] = v[o + i];
                version?.();
            },
        };
    }
    return {
        width: 1,
        get: () => t[propertyName],
        set: (v, o) => { t[propertyName] = asBool ? v[o] !== 0 : v[o]; version?.(); },
        setString: (v) => { t[propertyName] = v[0]; version?.(); },
    };
}

/// Callback: bind `target` to a property of node `nodeKey`; returns how many
/// values its setter takes (0: unavailable).
function _animBind(target, nodeKey, objectName, objectIndex, propertyName, propertyIndex, typeName, valueSize, path, nodeName) {
    const acc = _animAccessor(_animObject(nodeKey), objectName, objectIndex, propertyName, propertyIndex,
        typeName, valueSize, path, nodeName);
    if (!acc) return 0;
    _animTargets.set(target, acc);
    return acc.width;
}

/// Callback: a bound property's current value (number, boolean, string or array).
function _animRead(target) {
    return _animTargets.get(target)?.get();
}

let _animCallbacksSet = false;
function _animInit() {
    if (_animCallbacksSet) return;
    setAnimationCallbacks(_animFindNode, _animBind, _animRead);
    _animCallbacksSet = true;
}

/// Store what the mixers wrote since the last call into the JS objects.
function _animFlush() {
    if (!animationWritesPending()) return;
    const w = takeAnimationWrites();
    const [targets, starts, counts] = animWriteRecords(w);
    for (let i = 0; i < targets.length; i++) _animTargets.get(targets[i])?.set(w, starts[i], counts[i]); // glue: marshal
    const [stringTargets, strings] = animSplitPairs(takeAnimationStringWrites());
    for (let i = 0; i < stringTargets.length; i++) _animTargets.get(stringTargets[i])?.setString?.(strings[i]); // glue: marshal
    for (const t of takeAnimationReleased()) _animTargets.delete(t); // glue: marshal
}

// ---- Interpolants ----

const _INTERPOLANT_KIND = new Map();

/// three.js `Interpolant`: the seek and the built-in interpolations run in
/// Rust over a copy of the samples (taken again when `parameterPositions` or
/// `sampleValues` is replaced). A subclass that overrides `interpolate_`
/// still gets the Rust seek, then its own methods.
export class Interpolant {
    constructor(parameterPositions, sampleValues, sampleSize, resultBuffer) {
        this.parameterPositions = parameterPositions;
        this._cachedIndex = 0;
        this.resultBuffer = resultBuffer !== undefined ? resultBuffer : new sampleValues.constructor(sampleSize);
        this.sampleValues = sampleValues;
        this.valueSize = sampleSize;
        this.settings = null;
        this.DefaultSettings_ = {};
        this._w = null;
    }
    _wasm(kind) {
        if (!this._w || this._wTimes !== this.parameterPositions || this._wValues !== this.sampleValues) {
            this._w?.free?.();
            this._w = new WebInterpolant(kind, Float32Array.from(this.parameterPositions),
                Float32Array.from(this.sampleValues, Number), this.valueSize);
            this._wTimes = this.parameterPositions;
            this._wValues = this.sampleValues;
            this._wSettings = null;
        }
        const s = this.settings;
        const key = s ? `${s.endingStart},${s.endingEnd}` : null;
        if (key !== this._wSettings) {
            if (s) this._w.setSettings(s.endingStart, s.endingEnd); else this._w.clearSettings();
            this._wSettings = key;
        }
        return this._w;
    }
    evaluate(t) {
        const kind = _INTERPOLANT_KIND.get(this.constructor);
        const result = this.resultBuffer;
        if (kind !== undefined && this.interpolate_ === Interpolant.prototype.interpolate_) {
            const w = this._wasm(kind);
            const r = result instanceof Float64Array || Array.isArray(result) ? w.evaluate64(t) : w.evaluate32(t);
            for (let i = 0, n = r.length; i !== n; ++i) result[i] = r[i];
            return result;
        }
        // A JS subclass: the seek here, its template methods for the rest.
        const s = this._wasm(1).seek(t);
        this._cachedIndex = s[4];
        if (s[0] === 0) return this.copySampleValue_(s[1]);
        if (s[0] === 2) this.intervalChanged_(s[1], s[2], s[3]);
        return this.interpolate_(s[1], s[2], t, s[3]);
    }
    getSettings_() { return this.settings || this.DefaultSettings_; }
    copySampleValue_(index) {
        const result = this.resultBuffer, values = this.sampleValues, stride = this.valueSize;
        for (let i = 0; i !== stride; ++i) result[i] = values[index * stride + i];
        return result;
    }
    interpolate_() { throw new Error('call to abstract method'); }
    intervalChanged_() {}
}
export class DiscreteInterpolant extends Interpolant {}
export class LinearInterpolant extends Interpolant {}
export class CubicInterpolant extends Interpolant {
    constructor(parameterPositions, sampleValues, sampleSize, resultBuffer) {
        super(parameterPositions, sampleValues, sampleSize, resultBuffer);
        this.DefaultSettings_ = { endingStart: ZeroCurvatureEnding, endingEnd: ZeroCurvatureEnding };
    }
}
export class QuaternionLinearInterpolant extends Interpolant {}
/// three.js r165 `GLTFLoader`'s `GLTFCubicSplineInterpolant`, which it
/// makes for a CUBICSPLINE sampler (values `[in, value, out]` per key), and
/// its quaternion twin, which normalizes. Both run in Rust.
class GLTFCubicSplineInterpolant extends Interpolant {}
class GLTFCubicSplineQuaternionInterpolant extends GLTFCubicSplineInterpolant {}
_INTERPOLANT_KIND.set(DiscreteInterpolant, 0).set(LinearInterpolant, 1).set(CubicInterpolant, 2)
    .set(QuaternionLinearInterpolant, 3).set(GLTFCubicSplineInterpolant, 4).set(GLTFCubicSplineQuaternionInterpolant, 5);

// ---- Keyframe tracks ----

/// three.js `KeyframeTrack`. Its arrays are the ones three.js code reads;
/// `shift`, `scale`, `trim`, `optimize` and `validate` run in Rust.
/// `_version` is a fresh token whenever the arrays or interpolation change.
export class KeyframeTrack {
    constructor(name, times, values, interpolation) {
        if (name === undefined) throw new Error('THREE.KeyframeTrack: track name is undefined');
        if (times === undefined || times.length === 0) throw new Error('THREE.KeyframeTrack: no keyframes in track named ' + name);
        this.name = name;
        this.times = AnimationUtils.convertArray(times, this.TimeBufferType);
        this.values = AnimationUtils.convertArray(values, this.ValueBufferType);
        this._version = {};
        this.setInterpolation(interpolation || this.DefaultInterpolation);
    }
    static toJSON(track) {
        const trackType = track.constructor;
        if (trackType.toJSON !== KeyframeTrack.toJSON && typeof trackType.toJSON === 'function') {
            const json = trackType.toJSON(track);
            json.type = track.ValueTypeName;
            return json;
        }
        const w = track._toWasm();
        const json = JSON.parse(w.toJSON());
        w.free();
        return json;
    }
    InterpolantFactoryMethodDiscrete(result) { return new DiscreteInterpolant(this.times, this.values, this.getValueSize(), result); }
    InterpolantFactoryMethodLinear(result) { return new LinearInterpolant(this.times, this.values, this.getValueSize(), result); }
    InterpolantFactoryMethodSmooth(result) { return new CubicInterpolant(this.times, this.values, this.getValueSize(), result); }
    setInterpolation(interpolation) {
        const factoryMethod = this._interpolantFactory(interpolation);
        if (factoryMethod !== undefined) return this._useInterpolant(factoryMethod);
        // three.js falls back to the default once, with no interpolant yet,
        // and throws when the default has no factory either.
        if (this.createInterpolant === undefined) {
            const fallback = interpolation === this.DefaultInterpolation ? undefined : this._interpolantFactory(this.DefaultInterpolation);
            if (fallback === undefined) throw new Error('unsupported interpolation for ' + this.ValueTypeName + ' keyframe track named ' + this.name);
            this._useInterpolant(fallback);
        }
        console.warn('THREE.KeyframeTrack:', 'unsupported interpolation for ' + this.ValueTypeName + ' keyframe track named ' + this.name);
        return this;
    }
    _interpolantFactory(interpolation) {
        const method = animInterpolantFactoryName(interpolation);
        return method === undefined ? undefined : this[method];
    }
    _useInterpolant(factoryMethod) {
        this.createInterpolant = factoryMethod;
        this._gltfCubic = false;
        this._version = {};
        return this;
    }
    getInterpolation() {
        const m = this.createInterpolant;
        return animInterpolationOf(m === this.InterpolantFactoryMethodDiscrete, m === this.InterpolantFactoryMethodLinear,
            m === this.InterpolantFactoryMethodSmooth);
    }
    getValueSize() { return animValueSize(this.values.length, this.times.length); }
    /// The track as Rust data (the caller frees it).
    _toWasm() {
        const interp = this.createInterpolant?.isInterpolantFactoryMethodGLTFCubicSpline || this._gltfCubic
            ? 1 : (this.getInterpolation() ?? 0);
        const w = WebAnimTrack.fromJs(this.ValueTypeName, String(this.name), Float32Array.from(this.times, Number),
            this.values, interp);
        if (this.modifiers?.length) w.setModifiers(...TrackModifier._encode(this.modifiers));
        return w;
    }
    /// Take back the arrays of a Rust track (after an edit there).
    _fromWasm(w, inPlace) {
        const times = w.times;
        if (inPlace && this.times.length === times.length && ArrayBuffer.isView(this.times)) this.times.set(times);
        else this.times = AnimationUtils.convertArray(times, this.TimeBufferType);
        const values = w.jsValues;
        if (inPlace && this.values.length === values.length && ArrayBuffer.isView(this.values)) this.values.set(values);
        else this.values = AnimationUtils.convertArray(values, this.ValueBufferType);
        this._version = {};
    }
    /// Take a Rust track's values into this track's own array, as three.js
    /// edits them in place.
    _takeValues(w) {
        const v = w.jsValues;
        if (ArrayBuffer.isView(this.values) && this.values.length === v.length) this.values.set(v);
        else for (let k = 0; k < v.length; k++) this.values[k] = v[k];
    }
    _edit(op, inPlace) {
        const w = this._toWasm();
        op(w);
        this._fromWasm(w, inPlace);
        w.free();
        return this;
    }
    shift(timeOffset) { return timeOffset !== 0.0 ? this._edit((w) => w.shift(timeOffset), true) : this; }
    scale(timeScale) { return timeScale !== 1.0 ? this._edit((w) => w.scale(timeScale), true) : this; }
    trim(startTime, endTime) { return this._edit((w) => w.trim(startTime, endTime), false); }
    validate() {
        const w = this._toWasm();
        const ok = w.validate();
        w.free();
        return ok;
    }
    optimize() { return this._edit((w) => w.optimize(), false); }
    clone() {
        const track = new this.constructor(this.name, this.times.slice(), this.values.slice());
        track.createInterpolant = this.createInterpolant;
        if (this.modifiers) track.modifiers = this.modifiers.slice();
        return track;
    }
}
KeyframeTrack.prototype.TimeBufferType = Float32Array;
KeyframeTrack.prototype.ValueBufferType = Float32Array;
KeyframeTrack.prototype.DefaultInterpolation = InterpolateLinear;

export class BooleanKeyframeTrack extends KeyframeTrack { constructor(name, times, values) { super(name, times, values); } }
BooleanKeyframeTrack.prototype.ValueTypeName = 'bool';
BooleanKeyframeTrack.prototype.ValueBufferType = Array;
BooleanKeyframeTrack.prototype.DefaultInterpolation = InterpolateDiscrete;
BooleanKeyframeTrack.prototype.InterpolantFactoryMethodLinear = undefined;
BooleanKeyframeTrack.prototype.InterpolantFactoryMethodSmooth = undefined;
export class ColorKeyframeTrack extends KeyframeTrack {}
ColorKeyframeTrack.prototype.ValueTypeName = 'color';
export class NumberKeyframeTrack extends KeyframeTrack {}
NumberKeyframeTrack.prototype.ValueTypeName = 'number';
export class QuaternionKeyframeTrack extends KeyframeTrack {
    InterpolantFactoryMethodLinear(result) { return new QuaternionLinearInterpolant(this.times, this.values, this.getValueSize(), result); }
}
QuaternionKeyframeTrack.prototype.ValueTypeName = 'quaternion';
QuaternionKeyframeTrack.prototype.InterpolantFactoryMethodSmooth = undefined;
export class StringKeyframeTrack extends KeyframeTrack { constructor(name, times, values) { super(name, times, values); } }
StringKeyframeTrack.prototype.ValueTypeName = 'string';
StringKeyframeTrack.prototype.ValueBufferType = Array;
StringKeyframeTrack.prototype.DefaultInterpolation = InterpolateDiscrete;
StringKeyframeTrack.prototype.InterpolantFactoryMethodLinear = undefined;
StringKeyframeTrack.prototype.InterpolantFactoryMethodSmooth = undefined;
export class VectorKeyframeTrack extends KeyframeTrack {}
VectorKeyframeTrack.prototype.ValueTypeName = 'vector';

const _TRACK_TYPES = {
    number: NumberKeyframeTrack, vector: VectorKeyframeTrack, quaternion: QuaternionKeyframeTrack,
    color: ColorKeyframeTrack, bool: BooleanKeyframeTrack, string: StringKeyframeTrack,
};

/// A JS track for a Rust one (`like`: a track whose `createInterpolant` a
/// glTF cubic track should keep).
function _trackFromWasm(w, type, like) {
    const C = _TRACK_TYPES[type] || NumberKeyframeTrack;
    const values = w.jsValues;
    const interp = w.interpolation;
    const track = C === BooleanKeyframeTrack || C === StringKeyframeTrack
        ? new C(w.name, w.times, values) : new C(w.name, w.times, values, interp || undefined);
    if (interp === 0 && type !== 'bool' && type !== 'string') {
        if (like?.createInterpolant?.isInterpolantFactoryMethodGLTFCubicSpline) track.createInterpolant = like.createInterpolant;
        else track._gltfCubic = true;
    }
    return track;
}

/// Procedural modifiers on keyframe tracks (noise / cycles / stepped /
/// limit), Blender-style — set `track.modifiers`; the mixer applies them in
/// Rust when it samples the track.
export class TrackModifier {
    static noise({ amplitude = 0.05, frequency = 1, seed = 0 } = {}) { return { kind: 'noise', amplitude, frequency, seed }; }
    static cycles({ before = Infinity, after = Infinity } = {}) { return { kind: 'cycles', before, after }; }
    static stepped({ stepSize = 0.1 } = {}) { return { kind: 'stepped', stepSize }; }
    static limit({ min = -Infinity, max = Infinity } = {}) { return { kind: 'limit', min, max }; }
    static _encode(modifiers) { return animEncodeTrackModifiers(modifiers || []); }
    static remapTime(modifiers, t, track) {
        if (!modifiers?.length) return t;
        const [k, p] = TrackModifier._encode(modifiers);
        return trackModifierRemapTime(k, p, t, track?.times?.[track.times.length - 1] || 0);
    }
    static applyValue(modifiers, values, t) {
        if (!modifiers?.length) return values;
        const [k, p] = TrackModifier._encode(modifiers);
        const r = trackModifierApplyValue(k, p, Float64Array.from(values), t);
        for (let i = 0; i < values.length; i++) values[i] = r[i];
        return values;
    }
}

// ---- Clips ----

/// The Rust copy of a clip, made again when the clip or its tracks changed.
function _clipWasm(clip) {
    const tracks = clip.tracks;
    const c = clip._wasm;
    // What each track's copy was made from, compared item by item in Rust.
    const sig = [];
    for (const t of tracks) sig.push(t, t.times, t.values, t._version, t.name, t.createInterpolant, t.modifiers);
    if (c && c.tracks === tracks && c.uuid === clip.uuid && c.name === clip.name && c.duration === clip.duration
        && c.blendMode === clip.blendMode && animSameItems(c.sig, sig)) return c.w;
    c?.w.free();
    const w = new WebAnimClip(String(clip.name), clip.duration, clip.blendMode, String(clip.uuid));
    for (const t of tracks) { // glue: marshal
        const tw = t._toWasm ? t._toWasm() : KeyframeTrack.prototype._toWasm.call(t);
        w.addTrack(tw);
        tw.free();
    }
    clip._wasm = { w, tracks, uuid: clip.uuid, name: clip.name, duration: clip.duration, blendMode: clip.blendMode, sig };
    return w;
}

/// A JS clip for a Rust one (`like`: the clip whose tracks it came from).
function _clipFromWasm(w, ClipClass = AnimationClip, like = null) {
    const tracks = [];
    for (let i = 0; i < w.trackCount; i++) { // glue: marshal
        const tw = w.track(i);
        const prior = like?.tracks[animFindIndexBy(like.tracks, 'name', tw.name)];
        tracks.push(_trackFromWasm(tw, w.trackType(i), prior));
        tw.free();
    }
    const clip = new ClipClass(w.name, w.duration, tracks, w.blendMode);
    clip.uuid = w.uuid || undefined;
    return clip;
}

/// three.js `AnimationClip`.
export class AnimationClip {
    constructor(name = '', duration = -1, tracks = [], blendMode = NormalAnimationBlendMode) {
        this.name = name;
        this.tracks = tracks;
        this.duration = duration;
        this.blendMode = blendMode;
        this.uuid = MathUtils.generateUUID();
        if (this.duration < 0) this.resetDuration();
    }
    static parse(json) {
        const w = WebAnimClip.parse(JSON.stringify(json));
        const clip = _clipFromWasm(w, this);
        clip.uuid = json.uuid;
        w.free();
        return clip;
    }
    static toJSON(clip) {
        return JSON.parse(_clipWasm(clip).toJSON());
    }
    static CreateFromMorphTargetSequence(name, morphTargetSequence, fps, noLoop) {
        const w = WebAnimClip.createFromMorphTargetSequence(String(name), morphTargetSequence.map((m) => String(m.name)), fps, !!noLoop); // glue: marshal
        const clip = _clipFromWasm(w, this);
        w.free();
        return clip;
    }
    static findByName(objectOrClipArray, name) {
        let clipArray = objectOrClipArray;
        if (!Array.isArray(objectOrClipArray)) {
            const o = objectOrClipArray;
            clipArray = o.geometry && o.geometry.animations || o.animations;
        }
        return clipArray[animFindIndexBy(clipArray, 'name', name)] ?? null;
    }
    static CreateClipsFromMorphTargetSequences(morphTargets, fps, noLoop) {
        const list = WebAnimClip.createClipsFromMorphTargetSequences(morphTargets.map((m) => String(m.name)), fps, !!noLoop); // glue: marshal
        return list.map((w) => { const c = _clipFromWasm(w, this); w.free(); return c; }); // glue: marshal
    }
    static parseAnimation(animation, bones) {
        if (!animation) {
            console.error('THREE.AnimationClip: No animation in JSONLoader data.');
            return null;
        }
        const w = WebAnimClip.parseAnimation(JSON.stringify(animation), (bones || []).map((b) => String(b?.name ?? ''))); // glue: marshal
        if (!w) return null;
        const clip = _clipFromWasm(w, this);
        w.free();
        return clip;
    }
    resetDuration() {
        const w = _clipWasm(this);
        this.duration = w.resetDuration();
        this._wasm.duration = this.duration;
        return this;
    }
    // A track subclass overriding trim / validate / optimize gets its own
    // method called, per track, as three.js does; otherwise the clip's tracks
    // are edited in one call into Rust.
    trim() {
        if (!this._overridden('trim')) return this._editTracks((w) => w.trimTracks());
        for (const t of this.tracks) t.trim(0, this.duration); // glue: marshal
        return this;
    }
    validate() {
        if (!this._overridden('validate')) return _clipWasm(this).validateTracks();
        return this.tracks.every((t) => t.validate()); // glue: marshal
    }
    optimize() {
        if (!this._overridden('optimize')) return this._editTracks((w) => w.optimizeTracks());
        for (const t of this.tracks) t.optimize(); // glue: marshal
        return this;
    }
    /// Some track has its own `name` method, not KeyframeTrack's.
    _overridden(name) { return animAnyUnlike(this.tracks, name, KeyframeTrack.prototype[name]); }
    /// Edit the Rust copy, then give each track its new arrays.
    _editTracks(op) {
        const w = _clipWasm(this);
        op(w);
        this.tracks.forEach((t, i) => { // glue: marshal
            const tw = w.track(i);
            KeyframeTrack.prototype._fromWasm.call(t, tw, false);
            tw.free();
        });
        return this;
    }
    clone() {
        const tracks = [];
        for (let i = 0; i < this.tracks.length; i++) tracks.push(this.tracks[i].clone());
        return new this.constructor(this.name, this.duration, tracks, this.blendMode);
    }
    toJSON() { return this.constructor.toJSON(this); }
}

// ---- AnimationUtils ----

export const AnimationUtils = {
    /// JS array-type plumbing, as three.js has it.
    convertArray(array, type, forceClone) {
        if (!array || (!forceClone && array.constructor === type)) return array;
        if (typeof type.BYTES_PER_ELEMENT === 'number') return new type(array);
        return Array.prototype.slice.call(array);
    },
    isTypedArray(object) { return ArrayBuffer.isView(object) && !(object instanceof DataView); },
    getKeyframeOrder(times) { return Array.from(getKeyframeOrder(Float64Array.from(times, Number))); },
    sortedArray(values, stride, order) {
        const result = new values.constructor(values.length);
        const src = animSortedSourceIndices(values.length, stride, Uint32Array.from(order));
        for (let i = 0; i < src.length; i++) result[i] = values[src[i]];
        return result;
    },
    /// The AOS key flattener (keys may hold three.js math objects).
    flattenJSON(jsonKeys, times, values, valuePropertyName) {
        animFlattenJSON(jsonKeys, times, values, String(valuePropertyName));
    },
    subclip(sourceClip, name, startFrame, endFrame, fps = 30) {
        const w = _clipWasm(sourceClip).subclip(String(name), startFrame, endFrame, fps);
        const clip = _clipFromWasm(w, sourceClip.constructor, sourceClip);
        w.free();
        return clip;
    },
    makeClipAdditive(targetClip, referenceFrame = 0, referenceClip = targetClip, fps = 30) {
        const w = _clipWasm(targetClip);
        if (referenceClip === targetClip) w.makeClipAdditive(referenceFrame, fps);
        else w.makeClipAdditiveFrom(referenceFrame, _clipWasm(referenceClip), fps);
        // three.js edits the target's value arrays in place
        targetClip.tracks.forEach((t, i) => { // glue: marshal
            const tw = w.track(i);
            KeyframeTrack.prototype._takeValues.call(t, tw);
            tw.free();
        });
        targetClip.blendMode = AdditiveAnimationBlendMode;
        targetClip._wasm = null;
        w.free();
        return targetClip;
    },
};

// ---- PropertyBinding / PropertyMixer ----

/// three.js `PropertyBinding`: the parse and the node lookup in Rust, the
/// property on the JS object.
export class PropertyBinding {
    constructor(rootNode, path, parsedPath) {
        _animInit();
        this.path = path;
        this.parsedPath = parsedPath || PropertyBinding.parseTrackName(path);
        this.node = PropertyBinding.findNode(rootNode, this.parsedPath.nodeName);
        this.rootNode = rootNode;
        this._acc = undefined;
    }
    static create(root, path, parsedPath) {
        return root && root.isAnimationObjectGroup
            ? new PropertyBinding.Composite(root, path, parsedPath)
            : new PropertyBinding(root, path, parsedPath);
    }
    static sanitizeNodeName(name) { return sanitizeNodeName(String(name)); }
    static parseTrackName(trackName) {
        const r = parseTrackName(String(trackName));
        return { nodeName: r[1], objectName: r[2], objectIndex: r[3], propertyName: r[4], propertyIndex: r[5] };
    }
    static findNode(root, nodeName) {
        _animInit();
        const k = _animFindNode(_animKey(root), nodeName);
        return k === undefined ? null : _animObject(k);
    }
    bind() {
        const p = this.parsedPath;
        if (!this.node) this.node = PropertyBinding.findNode(this.rootNode, p.nodeName);
        this._acc = _animAccessor(this.node, p.objectName, p.objectIndex, p.propertyName, p.propertyIndex,
            'number', Infinity, this.path, p.nodeName);
        this.targetObject = this._acc ? this.node : undefined;
    }
    unbind() { this.node = null; this._acc = undefined; }
    getValue(buffer, offset) {
        if (this._acc === undefined) this.bind();
        const v = this._acc?.get();
        if (v === undefined) return;
        if (typeof v === 'number' || typeof v === 'boolean' || typeof v === 'string') buffer[offset] = v;
        else for (let i = 0; i < v.length; i++) buffer[offset + i] = v[i];
    }
    setValue(buffer, offset) {
        if (this._acc === undefined) this.bind();
        this._acc?.set(buffer, offset, this._acc.width);
    }
}
PropertyBinding.Composite = class Composite {
    constructor(targetGroup, path, optionalParsedPath) {
        const parsedPath = optionalParsedPath || PropertyBinding.parseTrackName(path);
        this._targetGroup = targetGroup;
        this._path = path;
        this._parsedPath = parsedPath;
        this._bindings = new Map();
    }
    _active() {
        const g = this._targetGroup;
        return g._objects.slice(g.nCachedObjects_).map((o) => {
            let b = this._bindings.get(o);
            if (!b) this._bindings.set(o, b = new PropertyBinding(o, this._path, this._parsedPath));
            return b;
        });
    }
    getValue(array, offset) { this._active()[0]?.getValue(array, offset); }
    setValue(array, offset) { for (const b of this._active()) b.setValue(array, offset); }
    bind() { for (const b of this._active()) b.bind(); }
    unbind() { for (const b of this._active()) b.unbind(); }
};

/// three.js `PropertyMixer` on its own (the mixer has its own, in Rust):
/// the accumulation and blending run in Rust; `buffer` is this side's copy,
/// passed over and back around each call.
export class PropertyMixer {
    constructor(binding, typeName, valueSize) {
        _animInit();
        this.binding = binding;
        this.valueSize = valueSize;
        const root = binding.rootNode ?? binding._targetGroup;
        this._w = new WebPropertyMixer(_animRootKey(root), String(binding.path), String(typeName), valueSize);
        this.buffer = typeName === 'string' || typeName === 'bool'
            ? new Array(valueSize * 5) : new Float64Array(valueSize * (typeName === 'quaternion' ? 6 : 5));
    }
    _call(f) {
        if (this.buffer instanceof Float64Array) this._w.setBuffer(this.buffer);
        const r = f(this._w);
        if (this.buffer instanceof Float64Array) this.buffer.set(this._w.buffer());
        _animFlush();
        return r;
    }
    get cumulativeWeight() { return this._w.cumulativeWeight; }
    get cumulativeWeightAdditive() { return this._w.cumulativeWeightAdditive; }
    get useCount() { return this._w.useCount; }
    set useCount(v) { this._w.useCount = v; }
    get referenceCount() { return this._w.referenceCount; }
    set referenceCount(v) { this._w.referenceCount = v; }
    accumulate(accuIndex, weight) { this._call((w) => w.accumulate(accuIndex, weight)); }
    accumulateAdditive(weight) { this._call((w) => w.accumulateAdditive(weight)); }
    apply(accuIndex) { this._call((w) => w.apply(accuIndex)); }
    saveOriginalState() { this._call((w) => w.saveOriginalState()); }
    restoreOriginalState() { this._call((w) => w.restoreOriginalState()); }
}

// ---- AnimationObjectGroup ----

/// three.js `AnimationObjectGroup`: the bookkeeping and per-object bindings
/// in Rust.
export class AnimationObjectGroup {
    constructor(...objects) {
        _animInit();
        this.isAnimationObjectGroup = true;
        this._uuid = MathUtils.generateUUID();
        this._w = new WebAnimationObjectGroup(_animKey(this), this._uuid, Uint32Array.from(objects, _animRootKey));
        const scope = this;
        this.stats = {
            objects: {
                get total() { return scope._w.stats()[0]; },
                get inUse() { return scope._w.stats()[1]; },
            },
            get bindingsPerObject() { return scope._w.stats()[2]; },
        };
    }
    get uuid() { return this._uuid; }
    set uuid(v) { this._uuid = v; this._w.uuid = String(v); }
    get nCachedObjects_() { return this._w.nCachedObjects; }
    get _objects() { return Array.from(this._w.objects(), _animObject); }
    add(...objects) { this._w.add(Uint32Array.from(objects, _animRootKey)); }
    remove(...objects) { this._w.remove(Uint32Array.from(objects, _animRootKey)); }
    uncache(...objects) { this._w.uncache(Uint32Array.from(objects, _animRootKey)); }
}

// ---- AnimationAction / AnimationMixer ----

const _A_TIME = 0, _A_TIME_SCALE = 1, _A_WEIGHT = 2, _A_ENABLED = 3, _A_PAUSED = 4, _A_LOOP = 5;
const _A_REPETITIONS = 6, _A_CLAMP = 7, _A_ZERO_START = 8, _A_ZERO_END = 9, _A_BLEND = 10;
const _A_EFFECTIVE_WEIGHT = 11, _A_EFFECTIVE_TIME_SCALE = 12, _A_RUNNING = 13, _A_SCHEDULED = 14;

/// Actions JS no longer holds are dropped on the Rust side too.
const _actionFinalizer = typeof FinalizationRegistry === 'function'
    ? new FinalizationRegistry(({ w, id }) => { try { w.forgetAction(id); } catch (_) { /* mixer gone */ } })
    : null;

/// three.js `AnimationAction`: state and logic in the Rust mixer; this holds
/// its number. Made by `mixer.clipAction`.
export class AnimationAction {
    constructor(mixer, clip, localRoot = null, blendMode = clip.blendMode, _id = undefined) {
        this._mixer = mixer;
        this._clip = clip;
        this._localRoot = localRoot;
        this._id = _id ?? mixer._make(clip, localRoot, blendMode);
    }
    get _w() { return this._mixer._w; }
    _get(f) { return this._w.actionGet(this._id, f); }
    _set(f, v) { this._w.actionSet(this._id, f, Number(v)); }
    get time() { return this._get(_A_TIME); }
    set time(v) { this._set(_A_TIME, v); }
    get timeScale() { return this._get(_A_TIME_SCALE); }
    set timeScale(v) { this._set(_A_TIME_SCALE, v); }
    get weight() { return this._get(_A_WEIGHT); }
    set weight(v) { this._set(_A_WEIGHT, v); }
    get enabled() { return this._get(_A_ENABLED) !== 0; }
    set enabled(v) { this._set(_A_ENABLED, v ? 1 : 0); }
    get paused() { return this._get(_A_PAUSED) !== 0; }
    set paused(v) { this._set(_A_PAUSED, v ? 1 : 0); }
    get loop() { return this._get(_A_LOOP); }
    set loop(v) { this._set(_A_LOOP, v); }
    get repetitions() { return this._get(_A_REPETITIONS); }
    set repetitions(v) { this._set(_A_REPETITIONS, v); }
    get clampWhenFinished() { return this._get(_A_CLAMP) !== 0; }
    set clampWhenFinished(v) { this._set(_A_CLAMP, v ? 1 : 0); }
    get zeroSlopeAtStart() { return this._get(_A_ZERO_START) !== 0; }
    set zeroSlopeAtStart(v) { this._set(_A_ZERO_START, v ? 1 : 0); }
    get zeroSlopeAtEnd() { return this._get(_A_ZERO_END) !== 0; }
    set zeroSlopeAtEnd(v) { this._set(_A_ZERO_END, v ? 1 : 0); }
    get blendMode() { return this._get(_A_BLEND); }
    set blendMode(v) { this._set(_A_BLEND, v); }
    get _startTime() { const t = this._w.startTime(this._id); return Number.isNaN(t) ? null : t; }
    play() { this._mixer._hold(this); this._w.play(this._id); _animFlush(); return this; }
    stop() { this._w.stop(this._id); _animFlush(); return this; }
    reset() { this._w.reset(this._id); return this; }
    isRunning() { return this._get(_A_RUNNING) !== 0; }
    isScheduled() { return this._get(_A_SCHEDULED) !== 0; }
    startAt(time) { this._w.startAt(this._id, time); return this; }
    setLoop(mode, repetitions) { this.loop = mode; this.repetitions = repetitions; return this; }
    setEffectiveWeight(weight) { this._w.setEffectiveWeight(this._id, weight); return this; }
    getEffectiveWeight() { return this._get(_A_EFFECTIVE_WEIGHT); }
    fadeIn(duration) { this._w.fadeIn(this._id, duration); return this; }
    fadeOut(duration) { this._w.fadeOut(this._id, duration); return this; }
    crossFadeFrom(fadeOutAction, duration, warp) { this._w.crossFadeFrom(this._id, fadeOutAction._id, duration, !!warp); return this; }
    crossFadeTo(fadeInAction, duration, warp) { fadeInAction.crossFadeFrom(this, duration, warp); return this; }
    stopFading() { this._w.stopFading(this._id); return this; }
    setEffectiveTimeScale(timeScale) { this._w.setEffectiveTimeScale(this._id, timeScale); return this; }
    getEffectiveTimeScale() { return this._get(_A_EFFECTIVE_TIME_SCALE); }
    setDuration(duration) { this._w.setDuration(this._id, duration); return this; }
    syncWith(action) { this._w.syncWith(this._id, action._id); return this; }
    halt(duration) { this._w.halt(this._id, duration); return this; }
    warp(startTimeScale, endTimeScale, duration) { this._w.warp(this._id, startTimeScale, endTimeScale, duration); return this; }
    stopWarping() { this._w.stopWarping(this._id); return this; }
    getMixer() { return this._mixer; }
    getClip() { return this._clip; }
    getRoot() { return this._localRoot || this._mixer._root; }
}

/// three.js `AnimationMixer`: runs in Rust; events reach listeners at the
/// point in the update three.js dispatches them.
export class AnimationMixer {
    constructor(root) {
        _animInit();
        this._root = root;
        this._w = new WebAnimationMixer(_animRootKey(root));
        /// Cached actions (held), and others JS may still hold.
        this._actions = new Map();
        this._loose = new Map();
        const scope = this;
        const s = (i) => scope._w.stats()[i];
        this.stats = {
            actions: { get total() { return s(0); }, get inUse() { return s(1); } },
            bindings: { get total() { return s(2); }, get inUse() { return s(3); } },
            controlInterpolants: { get total() { return s(4); }, get inUse() { return s(5); } },
        };
    }
    get time() { return this._w.time; }
    set time(v) { this._w.time = v; }
    get timeScale() { return this._w.timeScale; }
    set timeScale(v) { this._w.timeScale = v; }
    _rootArg(optionalRoot) {
        _animRootKey(this._root);
        return optionalRoot ? _animRootKey(optionalRoot) : NaN;
    }
    _make(clip, localRoot, blendMode) {
        const id = this._w.clipAction(_clipWasm(clip), this._rootArg(localRoot), blendMode ?? NaN);
        return id;
    }
    _hold(action) {
        if (this._actions.get(action._id) === action) return;
        this._loose.delete(action._id);
        this._actions.set(action._id, action);
    }
    /// After an uncache: actions the Rust mixer forgot are only weakly held.
    _reconcile() {
        animUncachedIds(Float64Array.from(this._actions.keys()), this._w.cachedActions()).forEach((id) => { // glue: marshal
            const a = this._actions.get(id);
            this._actions.delete(id);
            this._loose.set(id, new WeakRef(a));
            _actionFinalizer?.register(a, { w: this._w, id });
        });
    }
    _action(id, clip, localRoot) {
        if (id < 0) return null;
        let a = this._actions.get(id) ?? this._loose.get(id)?.deref();
        if (!a) a = new AnimationAction(this, clip, localRoot, undefined, id);
        this._hold(a);
        return a;
    }
    _clipOfUuid(uuid) {
        const clips = Array.from(this._actions.values(), (a) => a._clip);
        return clips[animFindIndexBy(clips, 'uuid', uuid)] ?? null;
    }
    clipAction(clip, optionalRoot, blendMode) {
        const root = optionalRoot || this._root;
        const clipObject = typeof clip === 'string' ? AnimationClip.findByName(root, clip) : clip;
        const rootKey = this._rootArg(optionalRoot);
        const blend = blendMode === undefined ? NaN : blendMode;
        if (clipObject !== null) {
            return this._action(this._w.clipAction(_clipWasm(clipObject), rootKey, blend), clipObject, optionalRoot ?? null);
        }
        const id = this._w.clipActionByUuid(String(clip), rootKey, blend);
        return this._action(id, this._clipOfUuid(String(clip)), optionalRoot ?? null);
    }
    existingAction(clip, optionalRoot) {
        const root = optionalRoot || this._root;
        const clipObject = typeof clip === 'string' ? AnimationClip.findByName(root, clip) : clip;
        const uuid = clipObject ? clipObject.uuid : clip;
        const id = this._w.existingAction(String(uuid), this._rootArg(optionalRoot));
        if (id < 0) return null;
        return this._actions.get(id) ?? this._loose.get(id)?.deref() ?? null;
    }
    stopAllAction() { this._w.stopAllAction(); _animFlush(); return this; }
    _dispatchFrom(e) {
        const action = this._actions.get(e[1]) ?? this._loose.get(e[1])?.deref();
        if (e[0] === 1) this.dispatchEvent({ type: 'finished', action, direction: e[2] });
        else this.dispatchEvent({ type: 'loop', action, loopDelta: e[2] });
    }
    /// Dispatch the events the Rust update stops at, one per resume (a
    /// listener may change the mixer before the update goes on).
    _run() {
        for (let e = this._w.resume(); e[0] !== 0; e = this._w.resume()) this._dispatchFrom(e); // glue: marshal
        _animFlush();
    }
    update(deltaTime) {
        const l = this._listeners;
        if (l && (l.finished?.length || l.loop?.length)) {
            this._w.beginUpdate(deltaTime);
            this._run();
        } else {
            this._w.updateAll(deltaTime);
            _animFlush();
        }
        return this;
    }
    setTime(timeInSeconds) {
        this._w.beginSetTime(timeInSeconds);
        this._run();
        return this;
    }
    getRoot() { return this._root; }
    uncacheClip(clip) { this._w.uncacheClip(String(clip.uuid)); _animFlush(); this._reconcile(); }
    uncacheRoot(root) { this._w.uncacheRoot(String(root.uuid)); _animFlush(); this._reconcile(); }
    uncacheAction(clip, optionalRoot) {
        const root = optionalRoot || this._root;
        const clipObject = typeof clip === 'string' ? AnimationClip.findByName(root, clip) : clip;
        const uuid = clipObject ? clipObject.uuid : clip;
        this._w.uncacheAction(String(uuid), this._rootArg(optionalRoot));
        _animFlush();
        this._reconcile();
    }
    addEventListener(type, listener) { EventDispatcherMixin.addEventListener.call(this, type, listener); }
    hasEventListener(type, listener) { return EventDispatcherMixin.hasEventListener.call(this, type, listener); }
    removeEventListener(type, listener) { EventDispatcherMixin.removeEventListener.call(this, type, listener); }
    dispatchEvent(event) { EventDispatcherMixin.dispatchEvent.call(this, event); }
}


// ---- Controls ----
/// A control moved the wasm camera: pose the JS camera to match (position,
/// up, and the rotation that looks at the wasm camera's target), so the
/// next render's `camera._sync()` pushes the same pose back.
function _cameraFromWasm(camera) {
    const w = camera?._w;
    if (!w?.readPosition) return;
    const p = w.readPosition(), t = w.readTarget();
    camera.position.set(p.x, p.y, p.z);
    const u = w.readUp?.();
    if (u) camera.up.set(u.x, u.y, u.z);
    camera.lookAt(t.x, t.y, t.z);
}
function _controlViewport(domElement) {
    const win = typeof window !== 'undefined' ? window : null;
    return shimControlViewport(domElement?.clientWidth, domElement?.clientHeight, win?.innerWidth, win?.innerHeight);
}
// An input event's modifiers as `three_shim::controls::orbit::modifier` bits:
// ctrl 1, meta 2, shift 4, touch 8.
function _controlModifiers(e) {
    return (e.ctrlKey ? 1 : 0) | (e.metaKey ? 2 : 0) | (e.shiftKey ? 4 : 0) | (e.pointerType === 'touch' ? 8 : 0);
}
// `three_shim::controls::orbit::kind`.
const _CONTROL_INPUT = { DOWN: 0, MOVE: 1, UP: 2, CANCEL: 3, WHEEL: 4, KEY_DOWN: 5, KEY_UP: 6 };
const _now = () => (typeof performance !== 'undefined' ? performance.now() : NaN);

// OrbitControls — three.js r165 over `three_shim::controls::orbit` (Rust):
// which pointers are tracked, what a button or a one- / two-finger touch
// starts, pinch, keyboard panning, wheel zoom (to the cursor), damping and
// its frame clock, saveState / reset, and when `start` / `end` / `change`
// fire are decided there. This class keeps the DOM listeners, pointer
// capture and the dispatch of what Rust reports.
export class OrbitControls {
    constructor(camera, domElement) {
        this._camera = camera;
        this.object = camera;
        this.domElement = domElement;
        this.enabled = true;
        this.enableDamping = false;
        this.dampingFactor = 0.05;
        this.autoRotate = false;
        this.autoRotateSpeed = 2.0;
        // three.js-compatible public knobs (passed to wasm with each event and update).
        this.target = camera?._lookAt ? camera._lookAt.clone() : new Vector3();
        // three.js's button and touch mapping, and pan in the screen plane
        // (MapControls swaps the buttons and pans over the ground).
        this.screenSpacePanning = true;
        this.mouseButtons = { LEFT: _MOUSE.ROTATE, MIDDLE: _MOUSE.DOLLY, RIGHT: _MOUSE.PAN };
        this.touches = { ONE: TOUCH.ROTATE, TWO: TOUCH.DOLLY_PAN };
        this.minDistance = 0.1;
        this.maxDistance = Infinity;
        this.minPolarAngle = 0;
        this.maxPolarAngle = Math.PI;
        this.minAzimuthAngle = -Infinity;
        this.maxAzimuthAngle = Infinity;
        this.enableZoom = true;
        this.enableRotate = true;
        this.enablePan = true;
        this.rotateSpeed = 1.0;
        this.zoomSpeed = 1.0;
        this.panSpeed = 1.0;
        this.zoomToCursor = false;
        this.keyPanSpeed = 7.0;
        this._keyElement = null;
        this._w = null;
        // The world `up` the orbit turns about: the camera's at construction,
        // as three.js takes it. Kept here because the wasm camera's up follows
        // its matrix whenever something syncs that (a render pass does), and
        // from above that is a direction in the floor.
        this._up = camera?.up ? camera.up.clone() : new Vector3(0, 1, 0);
        if (camera) {
            if (typeof camera._sync === 'function') camera._sync();
            // `_sync` carries the camera's matrix, whose y axis is not three.js's
            // world `up` once the camera tilts; the orbit turns about `up`.
            camera._w.setUp?.(camera.up.x, camera.up.y, camera.up.z);
            if (camera._lookAt) camera._w.lookAt(camera._lookAt.x, camera._lookAt.y, camera._lookAt.z);
            this._w = new WebOrbitControls(camera._w);
            this._w.setTarget(this.target.x, this.target.y, this.target.z);
            camera._orbitControlled = true;
            this.saveState();
        }

        this._onContextMenu = (e) => e.preventDefault();
        this._onPointerDown = (e) => this._input(_CONTROL_INPUT.DOWN, e, e.button);
        this._onPointerMove = (e) => this._input(_CONTROL_INPUT.MOVE, e, e.button);
        this._onPointerUp = (e) => this._input(_CONTROL_INPUT.UP, e, e.button);
        this._onWheel = (e) => this._input(_CONTROL_INPUT.WHEEL, e, e.deltaMode);
        this._onKeyDown = (e) => this._input(_CONTROL_INPUT.KEY_DOWN, e, e.keyCode);

        if (domElement?.addEventListener) {
            domElement.addEventListener('contextmenu', this._onContextMenu);
            domElement.addEventListener('pointerdown', this._onPointerDown);
            domElement.addEventListener('pointercancel', this._onPointerUp);
            domElement.addEventListener('wheel', this._onWheel, { passive: false });
            if (!domElement.style.touchAction) domElement.style.touchAction = 'none';
        }
    }
    /// The knobs and the element's size into wasm.
    _configure() {
        const win = typeof window !== 'undefined' ? window : null;
        const el = this.domElement;
        this._w.configure([
            this.enabled, this.enableRotate, this.enableZoom, this.enablePan, this.enableDamping,
            this.dampingFactor, this.autoRotate, this.autoRotateSpeed, this.minDistance, this.maxDistance,
            this.minPolarAngle, this.maxPolarAngle, this.minAzimuthAngle, this.maxAzimuthAngle,
            this.rotateSpeed, this.zoomSpeed, this.panSpeed, this.screenSpacePanning, this.zoomToCursor,
            this.keyPanSpeed, this.mouseButtons?.LEFT, this.mouseButtons?.MIDDLE, this.mouseButtons?.RIGHT,
            this.touches?.ONE, this.touches?.TWO,
        ], el?.clientWidth, el?.clientHeight, win?.innerWidth, win?.innerHeight);
    }
    /// One DOM event into wasm, and what it reports done here.
    _input(kind, e, button) {
        if (!this._w) return;
        this._configure();
        const rect = this.domElement?.getBoundingClientRect?.();
        if (rect) this._w.setRect(rect.left, rect.top, rect.width, rect.height);
        const flags = this._w.input(kind, e.clientX ?? 0, e.clientY ?? 0, button ?? 0, _controlModifiers(e),
            e.deltaY ?? 0, e.pointerId ?? 0);
        this._apply(flags, e);
    }
    /// `three_shim::controls::orbit::flag`: preventDefault 1, capture 2,
    /// start 4, update 8, release 16, end 32.
    _apply(flags, e) {
        const root = this.domElement;
        const doc = root?.ownerDocument || (typeof document !== 'undefined' ? document : null);
        if (flags & 1) e?.preventDefault?.();
        if (flags & 2) {
            root?.setPointerCapture?.(e.pointerId);
            doc?.addEventListener('pointermove', this._onPointerMove);
            doc?.addEventListener('pointerup', this._onPointerUp);
            doc?.addEventListener('pointercancel', this._onPointerUp);
        }
        if (flags & 4) this.dispatchEvent({ type: 'start' });
        if (flags & 8) this.update();
        if (flags & 16) {
            if (e) root?.releasePointerCapture?.(e.pointerId);
            doc?.removeEventListener('pointermove', this._onPointerMove);
            doc?.removeEventListener('pointerup', this._onPointerUp);
            doc?.removeEventListener('pointercancel', this._onPointerUp);
        }
        if (flags & 32) this.dispatchEvent({ type: 'end' });
    }
    listenToKeyEvents(domElement) {
        domElement.addEventListener('keydown', this._onKeyDown);
        this._keyElement = domElement;
    }
    stopListenToKeyEvents() {
        this._keyElement?.removeEventListener('keydown', this._onKeyDown);
        this._keyElement = null;
    }
    dispose() {
        if (this._w) this._apply(this._w.cancel(), null);
        const root = this.domElement;
        if (root?.removeEventListener) {
            root.removeEventListener('contextmenu', this._onContextMenu);
            root.removeEventListener('pointerdown', this._onPointerDown);
            root.removeEventListener('pointercancel', this._onPointerUp);
            root.removeEventListener('wheel', this._onWheel);
        }
        this.stopListenToKeyEvents();
        if (this._camera) this._camera._orbitControlled = false;
    }
    saveState() {
        const p = this._camera.position, t = this.target;
        this._w?.saveState(p.x, p.y, p.z, t.x, t.y, t.z, this._camera.zoom ?? 1);
    }
    reset() {
        const s = this._w?.savedState();
        if (!s) return;
        this._camera.position.set(s[0], s[1], s[2]);
        this.target.set(s[3], s[4], s[5]);
        if (this._camera.zoom !== undefined) {
            this._camera.zoom = s[6];
            this._camera.updateProjectionMatrix?.();
        }
        this.dispatchEvent({ type: 'change' });
        this.update();
    }
    update() {
        if (!this._w) return false;
        const p = this._camera.position, t = this.target;
        // three.js re-reads the camera's position and `target` at every
        // update, so either set from outside (an animation, a saved view)
        // moves the orbit: the pose as three.js holds it — position, target
        // and the world `up` the orbit turns about — not the camera's
        // matrix, whose own y axis is not `up` once it tilts.
        const up = this._up;
        this._camera._w.setUp?.(up.x, up.y, up.z);
        if (this._w.poseMoved(p.x, p.y, p.z, t.x, t.y, t.z)) {
            this._camera._w.setPosition?.(p.x, p.y, p.z);
            this._camera._w.lookAt?.(t.x, t.y, t.z);
            this._camera._lookAt?.set(t.x, t.y, t.z);
            this._w.setTarget(t.x, t.y, t.z);
            this._w.reseedFromCamera(this._camera._w);
        }
        this._configure();
        const changed = this._w.step(this._camera._w, _now());
        this._syncFromWasm();
        if (changed) this.dispatchEvent({ type: 'change' });
        return changed;
    }
    /// The wasm camera's new pose onto the JS camera: position, and the
    /// rotation that looks at the orbit target (its `lookAt`).
    _syncFromWasm() {
        _cameraFromWasm(this._camera);
        // three.js's controls leave `camera.up` as it was
        if (!this._camera.up.equals(this._up)) {
            this._camera.up.copy(this._up);
            const l = this._camera._w.readTarget();
            this._camera.lookAt(l.x, l.y, l.z);
        }
        const t = this._camera._w.readTarget();
        this.target.set(t.x, t.y, t.z);
    }
    resetFromCamera() {
        if (typeof this._camera._sync === 'function') this._camera._sync();
        if (this._camera._lookAt) this.target.copy(this._camera._lookAt);
        this._w?.reseedFromCamera(this._camera._w);
    }
}

// ---------------------------------------------------------------------------
// Cinematic camera helpers — additive; do NOT replace OrbitControls /
// AnimationMixer. Mirrors threers-animation SpeedRamp / CameraPath / shots.
// ---------------------------------------------------------------------------
/** Map linear 0..1 → shaped parameter (ease / cruise / smootherstep). */
export function speedRamp(kind, t, opts = {}) {
    if (typeof kind === 'function') return kind(shimCamClamp01(t));
    return shimCamSpeedRamp(kind ?? undefined, t, opts.easeIn, opts.easeOut);
}

function _v3(p) {
    if (p instanceof Vector3) return p.clone();
    if (Array.isArray(p)) return new Vector3(p[0], p[1], p[2]);
    if (p && typeof p === 'object') return new Vector3(p.x ?? 0, p.y ?? 0, p.z ?? 0);
    return new Vector3();
}

/// A `Vector3` from the first three numbers of a kernel's result.
function _v3Of(r) { return new Vector3(r[0], r[1], r[2]); }

/// Points as the flat `[x, y, z, …]` the camera kernels take.
function _flat3(points) {
    const out = [];
    for (const p of points) out.push(p.x, p.y, p.z);
    return out;
}

/// `{ position, target, fov }` as the `[pos, target, fov]` the pose kernels take.
function _camPose(p) {
    return [p.position.x, p.position.y, p.position.z, p.target.x, p.target.y, p.target.z, p.fov];
}

/// A `[pos, target, fov]` kernel result as `{ position, target, fov }`.
function _camPoseOf(r) {
    return { position: new Vector3(r[0], r[1], r[2]), target: new Vector3(r[3], r[4], r[5]), fov: r[6] };
}

function _sampleCurve(points, kind, u) {
    if (points?.length === 1) return points[0].clone();
    return _v3Of(shimCamSampleCurve(_flat3(points ?? []), kind ?? undefined, u));
}

/** World-space eye path (+ optional interest) with speed ramp + arc-length. */
export class CameraPath {
    constructor({
        points = [],
        kind = 'catmull',
        interest = [],
        interestKind = 'catmull',
        lookAhead = 1,
        fixedTarget = null,
        ramp = 'smoother',
        rampOpts = {},
        fov = null,
    } = {}) {
        this.points = points.map(_v3);
        this.kind = kind;
        this.interest = interest.map(_v3);
        this.interestKind = interestKind;
        this.lookAhead = lookAhead;
        this.fixedTarget = fixedTarget ? _v3(fixedTarget) : null;
        this.ramp = ramp;
        this.rampOpts = rampOpts;
        this.fov = fov;
        this._lengths = [];
        this.totalLength = 0;
        this.rebuildArcLength();
    }
    static catmullRom(points, opts = {}) {
        return new CameraPath({ ...opts, points, kind: 'catmull' });
    }
    static bezier(points, opts = {}) {
        return new CameraPath({ ...opts, points, kind: 'bezier' });
    }
    static linear(points, opts = {}) {
        return new CameraPath({ ...opts, points, kind: 'linear' });
    }
    withInterest(points, kind) {
        this.interest = points.map(_v3);
        if (kind) this.interestKind = kind;
        return this;
    }
    withRamp(ramp, rampOpts = {}) {
        this.ramp = ramp;
        this.rampOpts = rampOpts;
        return this;
    }
    withFixedTarget(target) {
        this.fixedTarget = _v3(target);
        this.lookAhead = 0;
        return this;
    }
    rebuildArcLength() {
        this._lengths = Array.from(shimCamArcLengths(_flat3(this.points), this.kind ?? undefined));
        this.totalLength = this._lengths[this._lengths.length - 1];
        return this;
    }
    _arcParameter(t) {
        return shimCamArcParameter(this._lengths, this.totalLength, t);
    }
    sampleEye(t) {
        const u = this._arcParameter(speedRamp(this.ramp, t, this.rampOpts));
        return _sampleCurve(this.points, this.kind, u);
    }
    sampleTarget(t) {
        const u = this._arcParameter(speedRamp(this.ramp, shimCamClamp01(t), this.rampOpts));
        const f = this.fixedTarget;
        return _v3Of(shimCamPathTarget(
            _flat3(this.points), this.kind ?? undefined, _flat3(this.interest), this.interestKind ?? undefined,
            f ? [f.x, f.y, f.z] : [], this.lookAhead, this.totalLength, u));
    }
}

function _applyCamView(cam, pos, look, fov) {
    cam.position.copy(pos);
    cam.lookAt?.(look);
    if (cam.isPerspectiveCamera && fov != null) {
        cam.fov = fov;
        cam.updateProjectionMatrix?.();
    }
    cam._sync?.();
}

/**
 * Additive cinematic helper for a three.js-shaped PerspectiveCamera.
 * @example
 * const anim = new THREE.CameraAnimator(camera);
 * anim.flyTo({ position, target, duration: 2, ramp: 'inOut', easeIn: 0.2, easeOut: 0.3 });
 * anim.followPath({ path, duration: 4 });
 * anim.update(dt);
 */
export class CameraAnimator {
    constructor(camera) {
        this.camera = camera;
        this._mode = 'idle'; // idle | fly | path
        this._from = { pos: new Vector3(), target: new Vector3(), fov: 50 };
        this._to = { pos: new Vector3(), target: new Vector3(), fov: 50 };
        this._path = null;
        this._elapsed = 0;
        this._duration = 0;
        this._ramp = 'cubicInOut';
        this._rampOpts = {};
        this._active = false;
    }
    stop() {
        this._active = false;
        this._mode = 'idle';
        return this;
    }
    flyTo({
        position, target, fov, duration = 1,
        easing, ramp, easeIn, easeOut,
    } = {}) {
        const cam = this.camera;
        this._from.pos.copy(cam.position);
        this._from.target.copy(cam._lookAt || new Vector3());
        this._from.fov = cam.fov ?? cam._fov ?? 50;
        this._to.pos.copy(position ? _v3(position) : cam.position);
        this._to.target.copy(target ? _v3(target) : this._from.target);
        this._to.fov = fov ?? this._from.fov;
        this._duration = shimCamNonNeg(duration);
        this._elapsed = 0;
        this._ramp = ramp || easing || 'cubicInOut';
        this._rampOpts = { easeIn, easeOut };
        this._mode = 'fly';
        this._active = true;
        return this;
    }
    /** Spherical orbit around the current look-at by azimuth/elevation deltas (radians). */
    orbitBy({
        azimuth = 0, elevation = 0, radiusDelta = 0,
        duration = 1, easing, ramp, easeIn, easeOut, fov,
    } = {}) {
        const cam = this.camera;
        const eye = cam.position;
        const tgt = (cam._lookAt || new Vector3()).clone();
        const toPos = _v3Of(shimCamOrbitBy([eye.x, eye.y, eye.z], [tgt.x, tgt.y, tgt.z], azimuth, elevation, radiusDelta));
        return this.flyTo({
            position: toPos, target: tgt, fov, duration,
            easing, ramp, easeIn, easeOut,
        });
    }
    /** Retarget look-at; set `holdEye: true` to keep eye and rebuild framing. */
    lookAt({ target, duration = 1, holdEye = false, easing, ramp, easeIn, easeOut } = {}) {
        const cam = this.camera;
        const tgt = _v3(target);
        if (holdEye) {
            return this.flyTo({
                position: cam.position.clone(), target: tgt, duration,
                easing, ramp, easeIn, easeOut,
            });
        }
        return this.flyTo({
            position: cam.position.clone(), target: tgt, duration,
            easing, ramp, easeIn, easeOut,
        });
    }
    /** Animate FOV only (push-in / pull-out). */
    setFov({ fov, duration = 1, easing, ramp, easeIn, easeOut } = {}) {
        const cam = this.camera;
        return this.flyTo({
            position: cam.position.clone(),
            target: (cam._lookAt || new Vector3()).clone(),
            fov, duration, easing, ramp, easeIn, easeOut,
        });
    }
    /**
     * Dolly-zoom / Vertigo: move along view axis while compensating FOV so
     * the subject framing stays approximately constant.
     */
    vertigo({
        targetFov, duration = 1, easing, ramp, easeIn, easeOut,
    } = {}) {
        const cam = this.camera;
        const eye = cam.position;
        const tgt = (cam._lookAt || new Vector3()).clone();
        const fov0 = cam.fov ?? cam._fov ?? 50;
        const fov1 = targetFov ?? fov0;
        // similar triangles: dist * tan(fov/2) ≈ constant framing size
        const toPos = _v3Of(shimCamVertigo([eye.x, eye.y, eye.z], [tgt.x, tgt.y, tgt.z], fov0, fov1));
        return this.flyTo({
            position: toPos, target: tgt, fov: fov1, duration,
            easing, ramp, easeIn, easeOut,
        });
    }
    /** Follow a {@link CameraPath} (or `{ points, kind, … }` options). */
    followPath({ path, duration = 1, ramp, easeIn, easeOut } = {}) {
        this._path = path instanceof CameraPath ? path : new CameraPath(path || {});
        if (ramp != null) this._path.withRamp(ramp, { easeIn, easeOut });
        this._duration = shimCamNonNeg(duration);
        this._elapsed = 0;
        this._ramp = this._path.ramp;
        this._rampOpts = this._path.rampOpts || {};
        this._mode = 'path';
        this._active = true;
        return this;
    }
    get isActive() { return this._active; }
    update(dt) {
        if (!this._active) return false;
        const [elapsed, u] = shimCamAnimatorStep(this._elapsed, this._duration, dt);
        this._elapsed = elapsed;
        const cam = this.camera;
        if (this._mode === 'path' && this._path) {
            const eye = this._path.sampleEye(u);
            const look = this._path.sampleTarget(u);
            const fov = this._path.fov != null ? this._path.fov : (cam.fov ?? cam._fov);
            _applyCamView(cam, eye, look, fov);
        } else {
            const s = speedRamp(this._ramp, u, this._rampOpts);
            const f = this._from, t = this._to;
            const p = _camPoseOf(shimCamLerpPose(
                _camPose({ position: f.pos, target: f.target, fov: f.fov }),
                _camPose({ position: t.pos, target: t.target, fov: t.fov }), s));
            _applyCamView(cam, p.position, p.target, p.fov);
        }
        if (u >= 1) {
            this._active = false;
            this._mode = 'idle';
        }
        return this._active;
    }
}

/**
 * Editorial shot list: hold / fly / path clips with cut or blend transitions.
 * Apply with `timeline.apply(camera)` each frame after `timeline.update(dt)`.
 */
export class ShotTimeline {
    constructor() {
        this.shots = [];
        this.time = 0;
        this.looping = true;
    }
    push(shot) {
        const index = this.shots.length;
        this.shots.push(shot);
        return index;
    }
    hold(name, { position, target, fov = 50, duration = 1, transition } = {}) {
        return this.push({
            name, duration, kind: 'hold',
            position: _v3(position), target: _v3(target), fov,
            transition: transition || { type: 'cut' },
        });
    }
    fly(name, {
        from, to, duration = 1, ramp = 'inOut', easeIn = 0.2, easeOut = 0.3, transition,
    } = {}) {
        return this.push({
            name, duration, kind: 'fly',
            from: {
                position: _v3(from.position),
                target: _v3(from.target),
                fov: from.fov ?? 50,
            },
            to: {
                position: _v3(to.position),
                target: _v3(to.target),
                fov: to.fov ?? from.fov ?? 50,
            },
            ramp, easeIn, easeOut,
            transition: transition || { type: 'cut' },
        });
    }
    path(name, { path, duration = 1, transition } = {}) {
        return this.push({
            name, duration, kind: 'path',
            path: path instanceof CameraPath ? path : new CameraPath(path || {}),
            transition: transition || { type: 'cut' },
        });
    }
    _durations() {
        return Float64Array.from(this.shots, (sh) => sh.duration);
    }
    duration() {
        return shimCamShotsDuration(this._durations());
    }
    seek(time) {
        this.time = shimCamShotsSeek(time, 0, this._durations(), this.looping);
        return this;
    }
    update(dt) {
        if (Number.isFinite(dt)) this.time = shimCamShotsSeek(this.time, dt, this._durations(), this.looping);
        return this;
    }
    _shotAt(time) {
        const [index, local] = shimCamShotAt(this._durations(), time);
        return { index, local };
    }
    _sampleShot(shot, local) {
        const u = shimCamShotProgress(shot.duration, local);
        if (shot.kind === 'hold') {
            return {
                position: shot.position.clone(),
                target: shot.target.clone(),
                fov: shot.fov,
            };
        }
        if (shot.kind === 'path') {
            return {
                position: shot.path.sampleEye(u),
                target: shot.path.sampleTarget(u),
                fov: shot.path.fov ?? 50,
            };
        }
        // fly
        const s = speedRamp(shot.ramp, u, { easeIn: shot.easeIn, easeOut: shot.easeOut });
        return _camPoseOf(shimCamLerpPose(_camPose(shot.from), _camPose(shot.to), s));
    }
    sample() {
        if (!this.shots.length) {
            return { position: new Vector3(), target: new Vector3(), fov: 50, shotIndex: -1, shotName: '' };
        }
        const { index, local } = this._shotAt(this.time);
        const cur = this.shots[index];
        let pose = this._sampleShot(cur, local);
        if (index > 0 && cur.transition && cur.transition.type === 'blend') {
            const b = shimCamShotBlend(cur.duration, cur.transition.duration ?? undefined, local);
            if (b !== undefined) {
                const prev = this.shots[index - 1];
                const prevPose = this._sampleShot(prev, prev.duration);
                const bu = speedRamp(
                    cur.transition.ramp || 'cubicInOut',
                    b,
                    { easeIn: cur.transition.easeIn, easeOut: cur.transition.easeOut },
                );
                pose = _camPoseOf(shimCamLerpPose(_camPose(prevPose), _camPose(pose), bu));
            }
        }
        pose.shotIndex = index;
        pose.shotName = cur.name || '';
        return pose;
    }
    apply(camera) {
        const pose = this.sample();
        _applyCamView(camera, pose.position, pose.target, pose.fov);
        return pose;
    }
}

// ---------------------------------------------------------------------------
// General motion primitives (mirror threers-animation Tween / Spring / Timeline)
// ---------------------------------------------------------------------------
/// An easing by name (src/three_shim/controls/tools.rs), or a user function.
function _ease(name, t) {
    if (typeof name === 'function') return name(t);
    return shimCamEase(name ?? undefined, t);
}

function _lerpScalar(a, b, t) { return shimCamLerp(a, b, t); }
function _lerpAny(a, b, t) {
    if (typeof a === 'number') return _lerpScalar(a, b, t);
    if (a?.isQuaternion || (a?.w != null && typeof a.slerp === 'function')) {
        const out = a.clone?.() || new Quaternion(a.x, a.y, a.z, a.w);
        return out.slerp(b, t);
    }
    if (a?.x != null && b?.x != null) {
        return new Vector3(
            _lerpScalar(a.x, b.x, t),
            _lerpScalar(a.y, b.y, t),
            _lerpScalar(a.z ?? 0, b.z ?? 0, t),
        );
    }
    return b;
}

/** A→B over a known duration. */
export class Tween {
    constructor(from, to, duration = 1) {
        this.from = from;
        this.to = to;
        this.duration = shimCamNonNeg(duration);
        this.delay = 0;
        this.easing = 'cubicOut';
        this.repeat = 0;
        this.yoyo = false;
        this.elapsed = 0;
        this._value = from?.clone?.() ?? from;
        this.finished = false;
        this.onUpdate = null;
        this.onComplete = null;
    }
    setEasing(e) { this.easing = e; return this; }
    setDelay(d) { this.delay = shimCamNonNeg(d); return this; }
    setRepeat(n, yoyo = false) { this.repeat = n; this.yoyo = yoyo; return this; }
    value() { return this._value; }
    isFinished() { return this.finished; }
    update(dt) {
        if (this.finished || !Number.isFinite(dt)) return this._value;
        const [elapsed, active, u, finished] = shimCamTweenStep(
            this.elapsed, this.delay, this.duration, this.repeat, !!this.yoyo, dt);
        this.elapsed = elapsed;
        if (!active) return this._value;
        this.finished = finished === 1;
        const e = _ease(this.easing, u);
        this._value = _lerpAny(this.from, this.to, e);
        this.onUpdate?.(this._value, e);
        if (this.finished) this.onComplete?.(this._value);
        return this._value;
    }
}

/// A spring's number or vector as the components the spring kernels take.
function _springParts(v) {
    return typeof v === 'number' ? [v] : [v.x, v.y, v.z ?? 0];
}

/** Damped spring chasing a moving target (no fixed duration). */
export class Spring {
    constructor(value, angularFrequency = 8, dampingRatio = 1) {
        this.value = typeof value === 'number' ? value : (value.clone?.() || value);
        this.velocity = typeof value === 'number' ? 0 : new Vector3();
        this.target = typeof value === 'number' ? value : (value.clone?.() || value);
        this.angularFrequency = shimCamNonNeg(angularFrequency);
        this.dampingRatio = shimCamNonNeg(dampingRatio);
        this.restThreshold = 1e-3;
    }
    static criticallyDamped(value, frequency = 8) {
        return new Spring(value, frequency, 1);
    }
    setTarget(t) {
        this.target = typeof t === 'number' ? t : (t.clone?.() || t);
        return this;
    }
    isSettled() {
        return shimCamSpringSettled(
            _springParts(this.value), _springParts(this.velocity), _springParts(this.target), this.restThreshold);
    }
    update(dt) {
        const r = shimCamSpringStep(
            _springParts(this.value), _springParts(this.velocity), _springParts(this.target),
            this.angularFrequency, this.dampingRatio, this.restThreshold, dt);
        if (typeof this.value === 'number') {
            this.value = r[0];
            this.velocity = r[1];
            return this.value;
        }
        this.value.set(r[0], r[1], r[2]);
        this.velocity.set(r[3], r[4], r[5]);
        return this.value;
    }
}

/** Shared clock with tracks, markers, and optional time remap. */
export class Timeline {
    constructor() {
        this.tracks = [];
        this.markers = [];
        this.time = 0;
        this.elapsed = 0;
        this.duration = 0;
        this.speed = 1;
        this.playing = true;
        this.repeat = 0;
        this.timeRemap = null;
    }
    add(start, duration, easing = 'linear') {
        const id = this.tracks.length;
        this.tracks.push({ start, duration: shimCamNonNeg(duration), easing });
        this.duration = shimCamTimelineEnd(this.duration, start, duration);
        return id;
    }
    then(duration, easing = 'linear') {
        return this.add(this.duration, duration, easing);
    }
    addMarker(time, name, data = null) {
        this.markers.push({ time, name, data });
        const order = shimCamMarkerOrder(Float64Array.from(this.markers, (m) => m.time));
        const sorted = Array.from(order, (i) => this.markers[i]);
        this.markers.splice(0, this.markers.length, ...sorted);
        return this;
    }
    setTimeRemap(fnOrSamples) {
        this.timeRemap = fnOrSamples;
        return this;
    }
    _remap(t) {
        const s = this.timeRemap;
        if (!s) return t;
        if (typeof s === 'function') return s(t);
        return shimCamTimelineRemap(Float64Array.from(s, (p) => p.t), Float64Array.from(s, (p) => p.v), t);
    }
    update(dt) {
        if (!this.playing || !Number.isFinite(dt)) return this;
        this.seek(shimCamTimelineAdvance(this.elapsed, dt, this.speed));
        return this;
    }
    seek(time) {
        this.elapsed = time;
        this.time = this._remap(shimCamTimelineWrap(time, this.duration, this.repeat));
        return this;
    }
    progressOf(id) {
        const tr = this.tracks[id];
        if (!tr) return 0;
        const u = shimCamTimelineProgress(this.time, tr.start, tr.duration);
        return u === undefined ? 0 : _ease(tr.easing, u);
    }
    valueOf(id, from, to) {
        return _lerpAny(from, to, this.progressOf(id));
    }
    markerAt(time = this.time) {
        const i = shimCamMarkerAt(Float64Array.from(this.markers, (m) => m.time), time);
        return i === undefined ? null : this.markers[i];
    }
}

/** Spring-lag follow for any Object3D position (secondary motion). */
export class ObjectSpring {
    constructor(object, { frequency = 6, damping = 1, property = 'position' } = {}) {
        this.object = object;
        this.property = property;
        const cur = object[property];
        this.spring = Spring.criticallyDamped(
            cur?.clone?.() || (typeof cur === 'number' ? cur : new Vector3()),
            frequency,
        );
        this.spring.dampingRatio = damping;
    }
    setTarget(target) {
        if (target?.position) this.spring.setTarget(target.position.clone());
        else this.spring.setTarget(target?.clone?.() || target);
        return this;
    }
    update(dt) {
        const v = this.spring.update(dt);
        const prop = this.object[this.property];
        if (typeof prop === 'number') this.object[this.property] = v;
        else prop?.copy?.(v);
        this.object._sync?.();
        return v;
    }
}

/**
 * Lightweight animated↔simulated pose blend (JS stand-in for PhysicsBlend).
 * Freezes the pose at limp/recover so a continuing clip cannot yank the fade.
 */
export class PoseBlend {
    constructor(target, duration = 0.25) {
        this.target = target;
        this.duration = shimCamNonNeg(duration);
        this.state = 'animated';
        this.elapsed = 0;
        this._anchorPos = target.position.clone();
        this._anchorQuat = target.quaternion?.clone?.() || new Quaternion();
        this._lastAnimPos = target.position.clone();
        this._lastAnimQuat = target.quaternion?.clone?.() || new Quaternion();
    }
    goLimp() {
        this.state = 'toSimulated';
        this.elapsed = 0;
        this._anchorPos.copy(this._lastAnimPos);
        this._anchorQuat.copy(this._lastAnimQuat);
        return this;
    }
    getUp() {
        this.state = 'toAnimated';
        this.elapsed = 0;
        this._anchorPos.copy(this.target.position);
        if (this.target.quaternion) this._anchorQuat.copy(this.target.quaternion);
        return this;
    }
    update(dt, animated, simulated) {
        const aPos = animated?.position || animated;
        const sPos = simulated?.position || simulated;
        const aQuat = animated?.quaternion;
        const sQuat = simulated?.quaternion;
        if (aPos) this._lastAnimPos.set(aPos.x, aPos.y, aPos.z);
        if (aQuat) this._lastAnimQuat.copy(aQuat);

        const state = this.state;
        if (state === 'animated') {
            this.target.position.copy(aPos);
            if (aQuat && this.target.quaternion) this.target.quaternion.copy(aQuat);
        }
        if (state === 'simulated') {
            this.target.position.copy(sPos);
            if (sQuat && this.target.quaternion) this.target.quaternion.copy(sQuat);
        }
        if (state !== 'animated' && state !== 'simulated') {
            const [elapsed, u, e] = shimCamPoseBlendStep(this.elapsed, this.duration, dt);
            this.elapsed = elapsed;
            const toSim = state === 'toSimulated';
            const pos = toSim ? sPos : aPos;
            const quat = toSim ? sQuat : aQuat;
            this.target.position.lerpVectors(this._anchorPos, pos, e);
            if (quat && this.target.quaternion) {
                this.target.quaternion.copy(this._anchorQuat).slerp(quat, e);
            }
            if (u >= 1) this.state = toSim ? 'simulated' : 'animated';
        }
        this.target._sync?.();
        return this.state;
    }
}

export class TrackballControls {
    constructor(camera, domElement) {
        this._w = new WebTrackballControls(camera._w);
        this._camera = camera;
        this.domElement = domElement;
        this.enabled = true;
        this._rotating = false;
        this._panning = false;
        this._lastX = 0; this._lastY = 0;
        if (domElement?.addEventListener) {
            domElement.addEventListener('pointerdown', (e) => { this._rotating = e.button === 0; this._panning = e.button === 2; this._lastX = e.clientX; this._lastY = e.clientY; });
            domElement.addEventListener('pointermove', (e) => {
                if (!this.enabled || (!this._rotating && !this._panning)) return;
                const dx = e.clientX - this._lastX, dy = e.clientY - this._lastY;
                this._lastX = e.clientX; this._lastY = e.clientY;
                this.update(dx, dy, 0, this._rotating, this._panning);
            });
            domElement.addEventListener('pointerup', () => { this._rotating = false; this._panning = false; });
            domElement.addEventListener('wheel', (e) => { if (this.enabled) this.update(0, 0, e.deltaY, false, false); });
        }
    }
    update(dx = 0, dy = 0, wheel = 0, rotating = false, panning = false) {
        const w = this.domElement?.clientWidth || (typeof window !== 'undefined' ? window.innerWidth : 800);
        const h = this.domElement?.clientHeight || (typeof window !== 'undefined' ? window.innerHeight : 600);
        this._w.update(this._camera._w, dx, dy, wheel, rotating, panning, w, h);
        _cameraFromWasm(this._camera);
    }
}
export class FirstPersonControls {
    constructor(camera, domElement) {
        this._w = new WebFirstPersonControls(camera._w);
        this._camera = camera;
        this.domElement = domElement;
        this.enabled = true;
        // The look drag and the held keys (W A S D, arrows) are tracked in
        // Rust (`three_shim::controls::orbit::FirstPersonInput`); a move
        // crosses with its movementX / movementY, a key with its keyCode.
        const input = (kind, e, x, y, button) => {
            if (this._w.input(camera._w, kind, x ?? 0, y ?? 0, button ?? 0, _controlModifiers(e), 0, e.pointerId ?? 0, this.enabled)) {
                _cameraFromWasm(this._camera);
            }
        };
        if (domElement?.addEventListener) {
            domElement.addEventListener('pointerdown', (e) => input(_CONTROL_INPUT.DOWN, e, e.clientX, e.clientY, e.button));
            domElement.addEventListener('pointerup', (e) => input(_CONTROL_INPUT.UP, e, e.clientX, e.clientY, e.button));
            domElement.addEventListener('pointermove', (e) => input(_CONTROL_INPUT.MOVE, e, e.movementX, e.movementY, e.button));
            domElement.addEventListener('keydown', (e) => input(_CONTROL_INPUT.KEY_DOWN, e, 0, 0, e.keyCode));
            domElement.addEventListener('keyup', (e) => input(_CONTROL_INPUT.KEY_UP, e, 0, 0, e.keyCode));
        }
    }
    /// three.js `update(delta)`: move by the held keys for `delta` seconds.
    update(delta) {
        this._w.step(this._camera._w, delta);
        _cameraFromWasm(this._camera);
    }
}
export class PointerLockControls { constructor(camera) { this._w = new WebPointerLockControls(camera._w); } }

// ---- Loaders ----
export class OBJLoader {
    constructor() { this._w = new WebObjLoader(); }
    parse(src) { const g = this._w.parse(src); return { geometry: g }; }
}
export class STLLoader {
    constructor() { this._w = new WebStlLoader(); }
    parse(buffer) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : buffer;
        return this._w.parse(u8);
    }
}
export class PLYLoader {
    constructor() { this._w = new WebPlyLoader(); }
    parse(buffer) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : buffer;
        return this._w.parse(u8);
    }
}
export class RGBELoader {
    constructor() { this._w = new WebHdrLoader(); }
    parse(buffer) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : buffer;
        return this._w.parse(u8);
    }
}

// ---- Audio ----
export class AudioListener { constructor() { this._w = new WebAudioListener(); } setMasterVolume(v) { this._w.setMasterVolume(v); } }
export class Audio extends Object3D {
    constructor(listener) { super(); this.type = 'Audio'; this.listener = listener; this._w = new WebAudio(); }
    setVolume(v) { this._w.setVolume(v); return this; }
    setLoop(l) { this._w.setLoop(l); return this; }
    play() { this._w.play(); return this; }
    stop() { this._w.stop(); return this; }
}

// ---- Post-FX ----
// three.js's EffectComposer and passes. Each class is a thin wrapper over a
// Rust pass in `crate::postprocessing` (`WebPass`); the composer's sequencing
// — read/write buffers, renderToScreen, swaps, masks — and every pass's own
// (mip chains, prepasses, accumulation) run in Rust. Properties and uniforms
// forward to the Rust pass by name, from the schema it describes: numbers and
// booleans on every assignment, vectors and colours as live three.js objects
// pushed before each render (so `pass.uniforms.center.value.set(x, y)` works
// as it does in three.js), textures as their wasm handles.

// Default projection uniforms for `WebGLRenderer.applyPostFx`.
function _defaultPostFxCam() {
    if (!_defaultPostFxCam._cache) {
        const proj = new Matrix4().identity();
        _defaultPostFxCam._cache = {
            near: 0.1, far: 100.0, kernelRadius: 8, kernelSize: 32,
            proj: proj.elements, invProj: proj.elements,
        };
    }
    return _defaultPostFxCam._cache;
}
function _postFxCameraFrom(camera, kernelRadius = 8, kernelSize = 32) {
    camera._sync();
    const proj = Array.from(camera._w.projectionMatrix());
    const inv = new Matrix4().fromArray(proj).invert();
    return {
        near: camera.near ?? 0.1,
        far: camera.far ?? 100.0,
        kernelRadius,
        kernelSize,
        proj,
        invProj: inv.elements,
    };
}

/** Seed `Math.random` and the passes' random stream (GlitchPass, SSAOPass)
 *  with the parity LCG: one stream, drawn from by JavaScript and Rust alike,
 *  as three.js's code all draws from `Math.random`. */
const _ppNativeRandom = Math.random;
export function seedRandom(seed) {
    _optional.seedRandom(seed >>> 0);
    Math.random = () => _optional.random();
}
export function unseedRandom() {
    _optional.unseedRandom?.();
    Math.random = _ppNativeRandom;
}

// Live three.js objects for the vector and colour parameters.
function _ppMakeLive(kind, arr) {
    const a = Array.isArray(arr) ? arr : [];
    if (kind === 'vec2') return new Vector2(a[0] ?? 0, a[1] ?? 0);
    if (kind === 'vec3') return new Vector3(a[0] ?? 0, a[1] ?? 0, a[2] ?? 0);
    if (kind === 'vec4') return new Vector4(a[0] ?? 0, a[1] ?? 0, a[2] ?? 0, a[3] ?? 0);
    if (kind === 'color') return new Color(a[0] ?? 0, a[1] ?? 0, a[2] ?? 0);
    return a.slice();
}
function _ppToArray(kind, v) {
    if (v == null) return [];
    if (typeof v === 'number' || typeof v === 'boolean') return v;
    if (kind === 'color') {
        const c = (v.isColor || v instanceof Color) ? v : new Color(v);
        // The linear working-space value, which is what the renderer uses.
        return [c.r, c.g, c.b];
    }
    if (Array.isArray(v) || ArrayBuffer.isView(v)) return Array.from(v);
    if (typeof v.x === 'number') {
        if (kind === 'vec2') return [v.x, v.y];
        if (kind === 'vec3') return [v.x, v.y, v.z];
        return [v.x, v.y, v.z ?? 0, v.w ?? 0];
    }
    return [];
}
// Wasm object ids for `objs` and everything under them.
// (NaN for an object with none, which `setObjects` drops.)
function _ppObjectIds(objs) {
    const ids = [];
    for (const o of objs || []) { // glue: marshal
        o?.traverse((c) => ids.push(c._handle?.id ?? NaN)); // glue: marshal
    }
    return ids;
}
function _ppTextureHandle(t) {
    return t?._w ?? t?.texture?._w ?? null;
}

// Define `pass.uniforms[name].value` / `pass[name]` accessors over `w`.
// How a parameter is read and written, by the mode `shimPassSchema` gives:
// `live` keeps a three.js object (pushed again by `_ppSync`), `held` the
// JavaScript value (a texture, a list of objects).
function _ppAccessors() {
    _ppAccessors.table ??= { get: _ppAccessorsGet(), set: _ppAccessorsSet() };
    return _ppAccessors.table;
}
function _ppAccessorsGet() {
    return {
        live: (pass, w, name, kind) => (pass._ppLive[name] ??= _ppMakeLive(kind, w.get(name))),
        held: (pass, w, name) => pass._ppHeld[name] ?? null,
        bool: (pass, w, name) => !!w.get(name),
        value: (pass, w, name) => w.get(name),
    };
}
function _ppAccessorsSet() {
    return {
    texture: (pass, w, name, kind, v) => {
        pass._ppHeld[name] = v;
        const h = _ppTextureHandle(v);
        return h ? w.setTexture(name, h) : w.clearTexture(name);
    },
    cubeTexture: (pass, w, name, kind, v) => {
        pass._ppHeld[name] = v;
        const h = _ppTextureHandle(v);
        return h ? w.setCubeTexture(name, h) : w.clearTexture(name);
    },
    objects: (pass, w, name, kind, v) => {
        pass._ppHeld[name] = v;
        return w.setObjects(name, new Float64Array(_ppObjectIds(v)));
    },
    // A vector or colour object stays live; anything else is pushed once.
    live: (pass, w, name, kind, v) => {
        delete pass._ppLive[name];
        if (v != null && typeof v === 'object' && (v.isColor || v instanceof Color || typeof v.x === 'number')) {
            pass._ppLive[name] = v;
        }
        return w.set(name, _ppToArray(kind, v));
    },
    floats: (pass, w, name, kind, v) => {
        pass._ppLive[name] = v;
        return w.set(name, _ppToArray(kind, v));
    },
    bool: (pass, w, name, kind, v) => w.set(name, v == null ? [] : !!v),
    number: (pass, w, name, kind, v) => w.set(name, v == null ? [] : Number(v)),
    };
}

// Define `pass.uniforms[name].value` / `pass[name]` accessors over `w`.
function _ppForward(pass, w, uniforms) {
    pass.uniforms = uniforms || {};
    pass._ppLive = {};
    pass._ppHeld = {};
    pass._ppKinds = {};
    for (const p of shimPassSchema(w)) { // glue: marshal
        _ppDefine(pass, w, p);
    }
}
function _ppDefine(pass, w, entry) {
    const { name, kind, uniform, get, set } = entry;
    const holder = uniform ? (pass.uniforms[name] ??= {}) : pass;
    const key = uniform ? 'value' : name;
    if (Object.getOwnPropertyDescriptor(holder, key)?.configurable === false) return;
    pass._ppKinds[name] = kind;
    Object.defineProperty(holder, key, {
        configurable: true,
        enumerable: true,
        get: () => _ppAccessors().get[get](pass, w, name, kind),
        set: (v) => { _ppAccessors().set[set](pass, w, name, kind, v); },
    });
}
// Push the live objects — mutated in place by the page — to the Rust pass.
function _ppSync(pass) {
    const w = pass._w;
    for (const name in pass._ppLive) { // glue: marshal
        w.set(name, _ppToArray(pass._ppKinds[name], pass._ppLive[name]));
    }
    for (const name in pass._ppHeld) { // glue: marshal
        _ppSyncHeld(w, name, pass._ppHeld[name]);
    }
}
function _ppSyncHeld(w, name, v) {
    if (Array.isArray(v)) w.setObjects(name, new Float64Array(_ppObjectIds(v)));
}

/** The base of every pass: `enabled`, `needsSwap`, `clear`,
 *  `renderToScreen` live on the Rust pass. */
class _Pass {
    constructor(w, uniforms) {
        this._w = w;
        this.isPass = true;
        _ppForward(this, w, uniforms);
    }
    get enabled() { return this._w.enabled; }
    set enabled(v) { this._w.enabled = !!v; }
    get needsSwap() { return this._w.needsSwap; }
    set needsSwap(v) { this._w.needsSwap = !!v; }
    get clear() { return this._w.clear; }
    set clear(v) { this._w.clear = !!v; }
    get renderToScreen() { return this._w.renderToScreen; }
    set renderToScreen(v) { this._w.renderToScreen = !!v; }
    setSize(width, height) { shimPassSetSize(this._w, '', width, height); }
    /** `[scene, camera]` for each scene reference, in the Rust pass's order. */
    _sceneRefs() { return []; }
    _beforeRender(_renderer) {}
    render(renderer, writeBuffer, readBuffer, deltaTime) {
        throw new Error(`${this.constructor.name}.render: passes run inside an EffectComposer`);
    }
    dispose() {}
}

function _ppWrapTarget(renderer, wrt, cache) {
    if (!wrt) return null;
    const hit = cache.get(wrt.id);
    if (hit) { wrt.free?.(); return hit; }
    const rt = new WebGLRenderTarget(wrt.width, wrt.height, { type: HalfFloatType });
    rt._w = wrt;
    if (renderer?._w?.renderTargetTexture) {
        rt.texture._w = renderer._w.renderTargetTexture(wrt);
        rt.texture._w_isExternal = true;
        rt.texture.isRenderTargetTexture = true;
    }
    cache.set(wrt.id, rt);
    return rt;
}

let _ppEmptyScene = null;
// An enabled pass's `[scene, camera]` references into `refs` (`[pass, n]`
// and the objects), and their ids into `ids` (NaN for none).
function _ppCollectRefs(p, refs, ids) {
    if (!p.enabled) return;
    p._sceneRefs().forEach(([scene, camera], n) => { // glue: marshal
        refs.passes.push([p, n]);
        refs.scenes.push(scene);
        refs.cameras.push(camera);
        ids.scenes.push(scene?.id ?? NaN);
        ids.cameras.push(camera?.id ?? NaN);
    });
}
// The chain runs in Rust, so a pass has to be one of the ported ones.
function _ppCheckPass(pass) {
    if (!(pass?._w instanceof WebPass)) {
        throw new Error('EffectComposer: only the built-in passes can be added — a pass '
            + 'implemented in JavaScript cannot run inside the Rust composer');
    }
}

/** three.js `EffectComposer(renderer, renderTarget)`. */
export class EffectComposer {
    constructor(renderer, renderTarget) {
        this.renderer = renderer;
        const pr = renderer?.getPixelRatio?.() ?? 1;
        const w = renderer?._width ?? renderer?._canvas?.width ?? 800;
        const h = renderer?._height ?? renderer?._canvas?.height ?? 600;
        if (renderTarget?._w) {
            this._w = WebEffectComposer.withTarget(renderTarget._w);
        } else {
            this._w = new WebEffectComposer(w, h, pr);
        }
        this._targets = new Map();
        this.passes = [];
        // three.js's: `render()` with no delta passes the time since the last.
        this.clock = new Clock();
    }
    get renderToScreen() { return this._w.renderToScreen; }
    set renderToScreen(v) { this._w.renderToScreen = !!v; }
    get readBuffer() { return _ppWrapTarget(this.renderer, this._w.readBuffer(), this._targets); }
    get writeBuffer() { return _ppWrapTarget(this.renderer, this._w.writeBuffer(), this._targets); }
    get renderTarget1() { return this.writeBuffer; }
    get renderTarget2() { return this.readBuffer; }
    addPass(pass) {
        _ppCheckPass(pass);
        this.passes.push(pass);
        this._w.addPass(pass._w);
    }
    insertPass(pass, index) {
        _ppCheckPass(pass);
        this.passes.splice(index, 0, pass);
        this._w.insertPass(pass._w, index);
    }
    removePass(pass) {
        const i = this.passes.indexOf(pass);
        if (i !== -1) {
            this.passes.splice(i, 1);
            this._w.removePass(pass._w);
        }
    }
    isLastEnabledPass(passIndex) {
        return shimComposerIsLastEnabled(this.passes.map((p) => p.enabled), passIndex); // glue: marshal
    }
    swapBuffers() { this._w.swapBuffers(); }
    setSize(width, height) { shimComposerSetSize(this._w, width, height); }
    setPixelRatio(ratio) { this._w.setPixelRatio(ratio); }
    reset(renderTarget) {
        if (renderTarget?._w) {
            const old = this._w;
            this._w = WebEffectComposer.withTarget(renderTarget._w);
            for (const p of this.passes) { // glue: marshal
                this._w.addPass(p._w);
            }
            old.free?.();
        } else {
            this._w.reset();
        }
        this._targets.clear();
    }
    render(deltaTime) {
        if (deltaTime === undefined) deltaTime = this.clock.getDelta();
        const renderer = this.renderer;
        // Each enabled pass's scene references; the Rust passes name scenes
        // and cameras by slot (three_shim::postfx::slots).
        const refs = { passes: [], scenes: [], cameras: [] };
        const ids = { scenes: [], cameras: [] };
        for (const p of this.passes) { // glue: marshal
            _ppSync(p);
            p._beforeRender(renderer);
            _ppCollectRefs(p, refs, ids);
        }
        const s = shimComposerSlots(new Float64Array(ids.scenes), new Float64Array(ids.cameras));
        if (s.scenes.length > 2 || s.cameras.length > 4) {
            throw new Error('EffectComposer: at most two scenes and four cameras per composer');
        }
        for (let k = 0; k < refs.passes.length; k++) { // glue: marshal
            refs.passes[k][0]._w.setSceneSlot(refs.passes[k][1], s.scene[k], s.camera[k]);
        }
        for (const k of s.pairs) { // glue: marshal
            renderer._prepareRender(refs.scenes[k], refs.cameras[k]);
        }
        // Particles, fur and candles move on the renderer's clock, as in
        // `renderer.render` — once a frame for each scene drawn.
        for (let j = 0; j < s.scenes.length; j++) { // glue: marshal
            renderer._stepFur(refs.scenes[s.scenes[j]]._w, refs.cameras[s.fur[j]]);
        }
        for (const k of s.cameras) { // glue: marshal
            refs.cameras[k]._sync?.();
        }
        const r = renderer._w;
        const c = Array.from(s.cameras4, (k) => refs.cameras[k]._w); // glue: marshal
        const scene = (j) => refs.scenes[s.scenes[j]]?._w ?? (_ppEmptyScene ??= new WebScene());
        const draw = [
            () => this._w.render0(r, deltaTime),
            () => this._w.render1(r, scene(0), c[0], c[1], c[2], c[3], deltaTime),
            () => this._w.render2(r, scene(0), scene(1), c[0], c[1], c[2], c[3], deltaTime),
        ];
        draw[s.arity]();
    }
    dispose() { this._w.free?.(); }
}

export class RenderPass extends _Pass {
    constructor(scene, camera, overrideMaterial = null, clearColor = null, clearAlpha = null) {
        super(WebPass.renderPass());
        this.scene = scene;
        this.camera = camera;
        this.overrideMaterial = overrideMaterial;
        if (clearColor !== null) this.clearColor = clearColor;
        if (clearAlpha !== null) this.clearAlpha = clearAlpha;
    }
    get overrideMaterial() { return this._override ?? null; }
    set overrideMaterial(m) {
        this._override = m;
        if (m?._w) this._w.setOverrideMaterial(m._w);
        else this._w.clearOverrideMaterial();
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// The shaders ShaderPass can run: three.js's `name` and uniforms, for the
// shaders the Rust side ports (a ShaderPass with another copies).
const _ppShader = (name, uniforms) => ({ name, uniforms, vertexShader: '', fragmentShader: '' });
export const CopyShader = _ppShader('CopyShader', { tDiffuse: { value: null }, opacity: { value: 1.0 } });
export const FXAAShader = _ppShader('FXAAShader', {
    tDiffuse: { value: null },
    resolution: { value: new Vector2(1 / 1024, 1 / 512) },
});
export const FilmShader = _ppShader('FilmShader', {
    tDiffuse: { value: null }, time: { value: 0.0 }, intensity: { value: 0.5 }, grayscale: { value: false },
});
export const DotScreenShader = _ppShader('DotScreenShader', {
    tDiffuse: { value: null }, tSize: { value: new Vector2(256, 256) },
    center: { value: new Vector2(0.5, 0.5) }, angle: { value: 1.57 }, scale: { value: 1.0 },
});
export const HalftoneShader = _ppShader('HalftoneShader', {
    tDiffuse: { value: null }, shape: { value: 1 }, radius: { value: 4 },
    rotateR: { value: Math.PI / 12 * 1 }, rotateG: { value: Math.PI / 12 * 2 }, rotateB: { value: Math.PI / 12 * 3 },
    scatter: { value: 0 }, width: { value: 1 }, height: { value: 1 }, blending: { value: 1 },
    blendingMode: { value: 1 }, greyscale: { value: false }, disable: { value: false },
});
export const DigitalGlitch = _ppShader('DigitalGlitch', {
    tDiffuse: { value: null }, tDisp: { value: null }, byp: { value: 0 }, amount: { value: 0.08 },
    angle: { value: 0.02 }, seed: { value: 0.02 }, seed_x: { value: 0.02 }, seed_y: { value: 0.02 },
    distortion_x: { value: 0.5 }, distortion_y: { value: 0.6 }, col_s: { value: 0.05 },
});
export const LuminosityShader = _ppShader('LuminosityShader', { tDiffuse: { value: null } });
export const LuminosityHighPassShader = _ppShader('LuminosityHighPassShader', {
    tDiffuse: { value: null }, luminosityThreshold: { value: 1.0 }, smoothWidth: { value: 1.0 },
    // `null`: a Color here would need the wasm module at import time; the
    // pass's own default is black.
    defaultColor: { value: null }, defaultOpacity: { value: 0.0 },
});
export const OutputShader = _ppShader('OutputShader', { tDiffuse: { value: null }, toneMappingExposure: { value: 1 } });
export const BrightnessContrastShader = _ppShader('BrightnessContrastShader', {
    tDiffuse: { value: null }, brightness: { value: 0 }, contrast: { value: 0 },
});
export const HueSaturationShader = _ppShader('HueSaturationShader', {
    tDiffuse: { value: null }, hue: { value: 0 }, saturation: { value: 0 },
});
export const ExposureShader = _ppShader('ExposureShader', { tDiffuse: { value: null }, exposure: { value: 1.0 } });
export const GammaCorrectionShader = _ppShader('GammaCorrectionShader', { tDiffuse: { value: null } });
export const VignetteShader = _ppShader('VignetteShader', {
    tDiffuse: { value: null }, offset: { value: 1.0 }, darkness: { value: 1.0 },
});
export const RGBShiftShader = _ppShader('RGBShiftShader', {
    tDiffuse: { value: null }, amount: { value: 0.005 }, angle: { value: 0.0 },
});
export const SepiaShader = _ppShader('SepiaShader', { tDiffuse: { value: null }, amount: { value: 1.0 } });
// `null` for the same reason as LuminosityHighPassShader's; the pass's own
// default is white.
export const ColorifyShader = _ppShader('ColorifyShader', { tDiffuse: { value: null }, color: { value: null } });
export const BleachBypassShader = _ppShader('BleachBypassShader', { tDiffuse: { value: null }, opacity: { value: 1.0 } });
export const TechnicolorShader = _ppShader('TechnicolorShader', { tDiffuse: { value: null } });
export const ColorCorrectionShader = _ppShader('ColorCorrectionShader', {
    tDiffuse: { value: null }, powRGB: { value: new Vector3(2, 2, 2) },
    mulRGB: { value: new Vector3(1, 1, 1) }, addRGB: { value: new Vector3(0, 0, 0) },
});
export const SobelOperatorShader = _ppShader('SobelOperatorShader', {
    tDiffuse: { value: null }, resolution: { value: new Vector2() },
});
export const HorizontalBlurShader = _ppShader('HorizontalBlurShader', { tDiffuse: { value: null }, h: { value: 1.0 / 512.0 } });
export const VerticalBlurShader = _ppShader('VerticalBlurShader', { tDiffuse: { value: null }, v: { value: 1.0 / 512.0 } });
export const KaleidoShader = _ppShader('KaleidoShader', { tDiffuse: { value: null }, sides: { value: 6.0 }, angle: { value: 0.0 } });
export const MirrorShader = _ppShader('MirrorShader', { tDiffuse: { value: null }, side: { value: 1 } });
// threers's own: barrel or pincushion distortion with radial chromatic
// aberration; a painted Kuwahara filter; a curved, scanlined CRT; heat haze
// (advance `time` each frame).
export const LensDistortionShader = _ppShader('LensDistortionShader', {
    tDiffuse: { value: null }, k1: { value: 0.15 }, k2: { value: 0.0 },
    scale: { value: 1.0 }, chromatic: { value: 0.01 },
});
export const KuwaharaShader = _ppShader('KuwaharaShader', { tDiffuse: { value: null }, radius: { value: 4 } });
export const CRTShader = _ppShader('CRTShader', {
    tDiffuse: { value: null }, curvature: { value: 0.08 }, scanlines: { value: 0.4 },
    lines: { value: 240.0 }, mask: { value: 0.25 },
});
export const HeatHazeShader = _ppShader('HeatHazeShader', {
    tDiffuse: { value: null }, strength: { value: 0.004 }, scale: { value: 6.0 },
    speed: { value: 2.0 }, time: { value: 0.0 },
});
// threers's own: AMD's contrast-adaptive sharpening; ordered dithering;
// posterize; pen hatching; water drops on the lens (advance `time`).
export const CASShader = _ppShader('CASShader', { tDiffuse: { value: null }, sharpness: { value: 0.5 } });
export const DitherShader = _ppShader('DitherShader', {
    tDiffuse: { value: null }, levels: { value: 4 }, scale: { value: 1 }, mono: { value: false },
});
export const PosterizeShader = _ppShader('PosterizeShader', { tDiffuse: { value: null }, levels: { value: 6 }, gamma: { value: 1 } });
export const HatchingShader = _ppShader('HatchingShader', {
    tDiffuse: { value: null }, spacing: { value: 6 }, thickness: { value: 1.2 }, tint: { value: 0 }, ink: { value: null },
});
export const LensDropsShader = _ppShader('LensDropsShader', {
    tDiffuse: { value: null }, amount: { value: 0.35 }, size: { value: 8 }, time: { value: 0 }, refraction: { value: 0.06 },
});
// threers's own: exposure scopes; print looks; vision modes; VHS; a radial
// zoom blur; letterbox and anamorphic squeeze; light leaks and a film
// burn; lens frost; colour vision deficiency and its correction.
export const ScopeShader = _ppShader('ScopeShader', {
    tDiffuse: { value: null }, mode: { value: 0 }, threshold: { value: 0.95 }, time: { value: 0 }, color: { value: null },
});
export const PrintShader = _ppShader('PrintShader', {
    tDiffuse: { value: null }, mode: { value: 0 }, misregistration: { value: 2 }, dot: { value: 6 }, grain: { value: 0.06 },
    ink1: { value: null }, ink2: { value: null },
});
export const VisionShader = _ppShader('VisionShader', {
    tDiffuse: { value: null }, mode: { value: 0 }, gain: { value: 4 }, noise: { value: 0.15 }, time: { value: 0 },
});
export const VHSShader = _ppShader('VHSShader', {
    tDiffuse: { value: null }, amount: { value: 0.6 }, tracking: { value: 0.3 }, noise: { value: 0.5 }, time: { value: 0 },
});
export const ZoomBlurShader = _ppShader('ZoomBlurShader', {
    tDiffuse: { value: null }, center: { value: new Vector2(0.5, 0.5) }, strength: { value: 0.15 }, samples: { value: 24 },
});
export const LetterboxShader = _ppShader('LetterboxShader', {
    tDiffuse: { value: null }, aspect: { value: 2.39 }, squeeze: { value: 1 }, color: { value: null },
});
export const LightLeakShader = _ppShader('LightLeakShader', {
    tDiffuse: { value: null }, amount: { value: 0.6 }, burn: { value: 0 }, time: { value: 0 }, seed: { value: 1 },
});
export const LensFrostShader = _ppShader('LensFrostShader', {
    tDiffuse: { value: null }, amount: { value: 0.5 }, scale: { value: 6 }, blur: { value: 6 },
});
export const ColorVisionShader = _ppShader('ColorVisionShader', {
    tDiffuse: { value: null }, mode: { value: 1 }, severity: { value: 1 }, daltonize: { value: false },
});
// threers's own: Panini and fisheye projection; retro palettes; stained
// glass and pointillism; selective colour; chroma key; ASCII art; a real
// lens's vignetting and breathing.
export const PaniniShader = _ppShader('PaniniShader', {
    tDiffuse: { value: null }, mode: { value: 0 }, fov: { value: 100 }, distance: { value: 1 }, fill: { value: 1 },
    fisheye: { value: 180 },
});
export const PaletteShader = _ppShader('PaletteShader', {
    tDiffuse: { value: null }, palette: { value: 0 }, dither: { value: 0.5 }, pixel: { value: 1 }, colors: { value: null },
});
export const MosaicShader = _ppShader('MosaicShader', { tDiffuse: { value: null }, mode: { value: 0 }, cell: { value: 16 }, lead: { value: 1.5 } });
export const SelectiveColorShader = _ppShader('SelectiveColorShader', {
    tDiffuse: { value: null }, hue: { value: 0 }, range: { value: 20 }, softness: { value: 15 },
});
export const ChromaKeyShader = _ppShader('ChromaKeyShader', {
    tDiffuse: { value: null }, key: { value: null }, threshold: { value: 0.08 }, softness: { value: 0.06 }, spill: { value: 0.7 },
    background: { value: null },
});
export const AsciiShader = _ppShader('AsciiShader', { tDiffuse: { value: null }, cell: { value: 8 }, colored: { value: false }, color: { value: null } });
export const LensVignetteShader = _ppShader('LensVignetteShader', {
    tDiffuse: { value: null }, fov: { value: 60 }, amount: { value: 1 }, breathing: { value: 1 },
});
// threers's own: ShaderPass(InvertShader) is InvertPass.
export const InvertShader = _ppShader('InvertShader', { tDiffuse: { value: null }, amount: { value: 1.0 } });

const _ppWarned = new Set();
const _ppCloneValue = (v) => (v?.clone ? v.clone() : v);
// A shader's own value through the accessor `_ppForward` put in its place.
function _ppSetInitial(u, v) {
    if (v != null && Object.getOwnPropertyDescriptor(u, 'value')?.set) u.value = v;
}
export class ShaderPass extends _Pass {
    constructor(shader, textureID = 'tDiffuse') {
        const name = shader?.name ?? 'unspecified';
        if (!WebPass.isKnownShader(name) && !_ppWarned.has(name)) {
            _ppWarned.add(name);
            console.warn(`ShaderPass: no port of "${name}"; the pass copies its input`);
        }
        // three.js clones the shader's uniforms; the ported ones forward,
        // a user shader's stay this plain object.
        const uniforms = {};
        const initial = {};
        for (const k in shader?.uniforms || {}) { // glue: marshal
            initial[k] = _ppCloneValue(shader.uniforms[k].value);
            uniforms[k] = { value: initial[k] };
        }
        super(WebPass.shaderPass(name), uniforms);
        for (const k in initial) { // glue: marshal
            _ppSetInitial(uniforms[k], initial[k]);
        }
        this.textureID = textureID;
        this.material = { uniforms: this.uniforms, name };
    }
}

/// three.js `FXAAPass()` (r172): `ShaderPass(FXAAShader)` whose
/// `resolution` follows `setSize`, which the composer calls.
export class FXAAPass extends ShaderPass {
    constructor() {
        super(FXAAShader);
    }
    setSize(width, height) {
        shimPassSetSize(this._w, 'FXAAPass', width, height);
        this.material.uniforms.resolution.value.fromArray(this._w.get('resolution'));
    }
}

export class TexturePass extends _Pass {
    constructor(map, opacity = 1.0) {
        super(WebPass.texturePass(opacity));
        if (map) this.map = map;
    }
}

export class CubeTexturePass extends _Pass {
    constructor(camera, tCube, opacity = 1) {
        super(WebPass.cubeTexturePass(opacity));
        this.camera = camera;
        if (tCube) this.tCube = tCube;
    }
    _sceneRefs() { return [[null, this.camera]]; }
}

export class ClearPass extends _Pass {
    constructor(clearColor = 0x000000, clearAlpha = 0) {
        const c = new Color(clearColor);
        super(WebPass.clearPass(c.r, c.g, c.b, !!clearColor, clearAlpha));
    }
}

export class MaskPass extends _Pass {
    constructor(scene, camera) {
        super(WebPass.maskPass());
        this.scene = scene;
        this.camera = camera;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}
export class ClearMaskPass extends _Pass {
    constructor() { super(WebPass.clearMaskPass()); }
}

export class OutputPass extends _Pass {
    constructor() { super(WebPass.outputPass()); }
    // three.js takes these from the renderer at render time.
    _beforeRender(renderer) {
        this._w.set('toneMapping', renderer?._toneMapping ?? renderer?.toneMapping ?? 0);
        this._w.set('toneMappingExposure', renderer?._toneMappingExposure ?? renderer?.toneMappingExposure ?? 1);
        this._w.set('srgbTransfer', (renderer?.outputColorSpace ?? 'srgb') !== 'srgb-linear');
    }
}

// Vector3s over a flat `[x, y, z, …]`.
function _ppVectors3(f) {
    const out = [];
    for (let i = 0; i < f.length; i += 3) { // glue: marshal
        out.push(new Vector3().fromArray(f, i));
    }
    return out;
}

export class UnrealBloomPass extends _Pass {
    constructor(resolution, strength, radius, threshold) {
        super(shimPassNew('UnrealBloomPass', [resolution?.x, resolution?.y, strength, radius, threshold]));
    }
    // three.js keeps the tints as `bloomTintColors`, an array of Vector3.
    get bloomTintColors() {
        this._tints ??= _ppVectors3(this._w.get('bloomTintColors') || []);
        return this._tints;
    }
    set bloomTintColors(v) { this._tints = v; }
    _beforeRender() {
        if (this._tints) this._w.set('bloomTintColors', this._tints.flatMap((t) => [t.x, t.y, t.z]));
    }
}

export class BloomPass extends _Pass {
    constructor(strength = 1, kernelSize = 25, sigma = 4) {
        super(WebPass.bloomPass(strength, kernelSize, sigma));
    }
}

export class FilmPass extends _Pass {
    constructor(intensity = 0.5, grayscale = false) {
        super(WebPass.filmPass(intensity, grayscale));
    }
}

export class DotScreenPass extends _Pass {
    constructor(center, angle, scale) {
        super(WebPass.dotScreenPass(center?.x ?? 0.5, center?.y ?? 0.5, angle ?? 1.57, scale ?? 1.0));
    }
}

export class HalftonePass extends _Pass {
    constructor(width, height, params = {}) {
        super(shimPassNew('HalftonePass', [width, height]));
        shimPassAssign(this._w, params);
    }
}

export class GlitchPass extends _Pass {
    constructor(dt_size = 64) {
        super(WebPass.glitchPass(dt_size));
    }
    // threers extension: draw without DigitalGlitch's per-pixel snow.
    get _skipSnow() { return !this._w.get('snow'); }
    set _skipSnow(v) { this._w.set('snow', !v); }
}

export class AfterimagePass extends _Pass {
    constructor(damp = 0.96) { super(WebPass.afterimagePass(damp)); }
}

// threers's own, not three.js's: a colour negative, CSS `invert(amount)`.
export class InvertPass extends _Pass {
    constructor(amount = 1.0) { super(WebPass.invertPass(amount)); }
}

// threers's own: an unsharp mask (`amount`, 1 the classic 3×3 sharpen).
export class SharpenPass extends _Pass {
    constructor(amount = 0.5) { super(WebPass.sharpenPass(amount)); }
}

// threers's own: zero-mean film grain (`amount`, `size` in pixels, `colored`).
export class GrainPass extends _Pass {
    constructor(amount = 0.08, size = 1, colored = false) {
        super(WebPass.grainPass(amount, size, !!colored));
    }
}

// threers's own: camera motion blur, from a depth prepass and the camera's
// last frame (`intensity`, `samples`, `maxBlur`); with `perObject`, moving
// meshes blur too.
export class MotionBlurPass extends _Pass {
    constructor(scene, camera, { intensity = 1.0, samples = 16, maxBlur = 0.05, perObject = false } = {}) {
        super(WebPass.motionBlurPass());
        this.scene = scene;
        this.camera = camera;
        this.intensity = intensity;
        this.samples = samples;
        this.maxBlur = maxBlur;
        this.perObject = perObject;
    }
    /** Forget the last frame's camera, after a cut. */
    reset() { this._w.motionBlurReset(); }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: light shafts, a radial blur of an occlusion mask toward the
// light on screen. With no `sources` the background lets light through near
// `lightPosition` (a point, or with `directional` the direction to a sun);
// with `sources` those meshes do and the light is their centre.
export class GodRaysPass extends _Pass {
    constructor(scene, camera, {
        lightPosition = null, directional = false, sources = [], ignore = [],
        color = null, intensity = 0.8, density = 1.0, decay = 0.97, samples = 64,
        sunSize = null, resolution = 0.5,
    } = {}) {
        super(WebPass.godRaysPass());
        this.scene = scene;
        this.camera = camera;
        if (lightPosition) this.lightPosition = lightPosition;
        this.directional = directional;
        this.sources = sources;
        this.ignore = ignore;
        if (color != null) this.color = color;
        this.intensity = intensity;
        this.density = density;
        this.decay = decay;
        this.samples = samples;
        this.sunSize = sunSize ?? (sources.length ? 0 : 0.3);
        this.resolution = resolution;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: a screen-space lens flare — ghosts, a halo and an
// anamorphic streak from every pixel brighter than `threshold`.
export class LensFlarePass extends _Pass {
    constructor(options = {}) {
        super(WebPass.lensFlarePass());
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
}

// threers's own: depth of field from a circle of confusion (`focus`,
// `range`, `blur` in pixels, `samples`), or with `tiltShift` sharp in a band
// (`center`, `band`, `feather`) across the screen; the aperture shapes the
// bokeh (`blades`, `bladeRotation`, `squeeze`, `catEye`).
export class DepthOfFieldPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.depthOfFieldPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: ink lines wherever depth jumps or the surface turns
// (`depthThreshold`, `normalThreshold`, `thickness`, `opacity`, `color`, and
// `paper` to draw on white).
export class InkEdgesPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.inkEdgesPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: film's red glow around highlights (`threshold`, `radius`, `strength`, `color`).
export class HalationPass extends _Pass {
    constructor(options = {}) {
        super(WebPass.halationPass());
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
}

// threers's own: exponential height fog lit by the sun (`color`, `density`, `falloff`,
// `baseHeight`, `start`, `maxOpacity`, `skyDistance`, `sunColor`, `sunDirection`, `sunExponent`).
export class HeightFogPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.heightFogPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: short screen-space shadows toward `lightDirection` (`length`,
// `steps`, `thickness`, `intensity`).
export class ContactShadowsPass extends _Pass {
    constructor(scene, camera, lightDirection = null, options = {}) {
        super(WebPass.contactShadowsPass());
        this.scene = scene;
        this.camera = camera;
        if (lightDirection) this.lightDirection = lightDirection;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: one bounce of screen-space indirect light (`radius`, `rays`, `steps`,
// `thickness`, `intensity`, `resolution`).
export class SSGIPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.ssgiPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: screen-space subsurface scattering in `objects` (`width`, `strength`, `falloff`).
export class SubsurfacePass extends _Pass {
    constructor(scene, camera, objects = [], options = {}) {
        super(WebPass.subsurfacePass());
        this.scene = scene;
        this.camera = camera;
        this.objects = objects;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: temporal antialiasing that follows motion, in place of a RenderPass
// (`feedback`, `gamma`, `jitter`); `reset()` after a cut.
export class TemporalAAPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.temporalAaPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    reset() { this._w.temporalReset(); }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: an oil-paint look, anisotropic Kuwahara (`radius`, `sharpness`, `anisotropy`).
export class OilPaintPass extends _Pass {
    constructor(options = {}) {
        super(WebPass.oilPaintPass());
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
}

// threers's own: pixel sorting of runs between `low` and `high` luminance (`iterations`, `vertical`).
export class PixelSortPass extends _Pass {
    constructor(options = {}) {
        super(WebPass.pixelSortPass());
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
}

// threers's own: histogram-metered auto exposure (`low`, `high`, `key`, `speed`, `minEv`, `maxEv`); `reset()` after a cut.
export class AutoExposurePass extends _Pass {
    constructor(options = {}) {
        super(WebPass.autoExposurePass());
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    reset() { this._w.temporalReset(); }
}

// threers's own: local tone mapping (`compression`, `detail`, `radius`).
export class LocalToneMapPass extends _Pass {
    constructor(options = {}) {
        super(WebPass.localToneMapPass());
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
}

// threers's own: datamosh — the last picture carried along the motion, refreshed in blocks
// (`amount`, `refresh`, `block`, `keyframeEvery`); `keyframe()` for the true picture.
export class DatamoshPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.datamoshPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    keyframe() { this._w.datamoshKeyframe(); }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: a frame `t` of the way from the last to this one, along the motion;
// `hold` reuses the pair (with the RenderPass disabled) for in-between frames.
export class FrameInterpolationPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.frameInterpolationPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: rain (`mode` 0) or snow (1) hidden behind nearer things (`intensity`,
// `speed`, `wind`, `size`, `color`, `lensDrops`).
export class PrecipitationPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.precipitationPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: stereo 3D from depth — `mode` 0 red/cyan anaglyph, 1 side by side
// (`separation`, `convergence`).
export class StereoPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.stereoPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: a pencil sketch along the shapes (`length`, `density`, `edges`).
export class PencilSketchPass extends _Pass {
    constructor(options = {}) {
        super(WebPass.pencilSketchPass());
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
}

// threers's own: temporal upscaling, in place of a RenderPass — the scene drawn at
// `scale` and rebuilt full size over frames (`feedback`, `gamma`); `reset()` after a cut.
export class TemporalUpscalePass extends _Pass {
    constructor(scene, camera, scale = 0.67, options = {}) {
        super(WebPass.temporalUpscalePass());
        this.scene = scene;
        this.camera = camera;
        if (typeof scale === 'number') this.scale = scale;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    reset() { this._w.temporalReset(); }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: diffraction spikes from bright points (`threshold`, `blades`, `length`,
// `falloff`, `rotation`, `chroma`, `intensity`, `color`).
export class StarburstPass extends _Pass {
    constructor(options = {}) {
        super(WebPass.starburstPass());
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
}

// threers's own: the aperture's diffraction over the whole frame, convolved through an
// FFT — rings, spikes and scatter from every pixel by its brightness (`intensity`,
// `size`, `blades`, `rotation`, `obstruction`, `vanes`, `vaneWidth`, `spectral`,
// `scatter`, `resolution`).
export class GlarePass extends _Pass {
    constructor(options = {}) {
        super(shimPassNew('GlarePass', []));
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
}

// threers's own: progressive rendering in place of a RenderPass — one jittered sample
// a frame averaged into a 32-bit mean while nothing moves (`jitter`, `maxSamples`,
// `autoReset`; `samples` counts them). `reset()` starts over; `renderTarget` is the
// mean, linear, for `readRenderTargetPixels` or `EXRExporter`.
export class AccumulatePass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(shimPassNew('AccumulatePass', []));
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    reset() { this._w.temporalReset(); }
    get renderTarget() {
        const wrt = this._w.outputTarget();
        if (!wrt) return null;
        this._targets ??= new Map();
        return _ppWrapTarget(this._renderer, wrt, this._targets);
    }
    _beforeRender(renderer) { this._renderer = renderer; }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: exposure scopes — `mode` 1 false colour, 2 zebra, 3 focus peaking —
// and a waveform and RGB histogram (`waveform`, `histogram`, `size`, `opacity`).
export class ScopesPass extends _Pass {
    constructor(options = {}) {
        super(WebPass.scopesPass());
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
}

// threers's own: watercolour (`radius`, `edges`, `granulation`, `paper`, `wobble`).
export class WatercolorPass extends _Pass {
    constructor(options = {}) {
        super(WebPass.watercolorPass());
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
}

// threers's own: cel shading as a post pass (`bands`, `softness`, `outline`, `thickness`, `color`).
export class CelShadingPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.celShadingPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: a white model — near-white clay in soft bands under a camera light, creases
// darkened, edges inked (`light`, `bands`, `softness`, `shadow`, `cavity`, `tint`, `background`,
// `keepBackground`, `outline`, `thickness`, `color`).
export class FormStudyPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.formStudyPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: a rolling shutter that leans what moves (`readout`).
export class RollingShutterPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.rollingShutterPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

// threers's own: underwater — absorption by distance and caustics (`absorption`, `color`,
// `caustics`, `causticScale`, `speed`).
export class UnderwaterPass extends _Pass {
    constructor(scene, camera, options = {}) {
        super(WebPass.underwaterPass());
        this.scene = scene;
        this.camera = camera;
        for (const [k, v] of Object.entries(options)) this[k] = v;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

/** three.js `LUTPass({ lut, intensity })`; `lut` a `Data3DTexture` (or the
 *  `texture3D` a LUT loader returns). */
export class LUTPass extends _Pass {
    constructor(options = {}, legacySize) {
        // The shim once took `(lut, lutSize)`.
        const opts = (options && (options.isTexture || options.image || options.isData3DTexture))
            ? { lut: options, lutSize: legacySize } : options;
        super(shimPassNew('LUTPass', [opts.intensity]));
        this.lut = opts.lut || null;
    }
    get lut() { return this._lut ?? null; }
    set lut(v) {
        this._lut = v;
        shimPassSetLut(this._w, v?.image?.width, v?.image?.data);
    }
}

export class SMAAPass extends _Pass {
    constructor(width = 1, height = 1) { super(WebPass.smaaPass(width | 0, height | 0)); }
}

export class BokehPass extends _Pass {
    constructor(scene, camera, params = {}) {
        super(WebPass.bokehPass(params.focus ?? 1.0, params.aperture ?? 0.025, params.maxblur ?? 1.0));
        this.scene = scene;
        this.camera = camera;
        this.uniforms.aspect.value = camera?.aspect ?? 1;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

export class SSAOPass extends _Pass {
    constructor(scene, camera, width = 512, height = 512, kernelSize = 32) {
        super(WebPass.ssaoPass(width | 0, height | 0, kernelSize));
        this.scene = scene;
        this.camera = camera;
    }
    get kernel() {
        const k = this._w.ssaoKernel();
        const out = [];
        for (let i = 0; i < k.length; i += 3) out.push(new Vector3(k[i], k[i + 1], k[i + 2]));
        return out;
    }
    generateSampleKernel(kernelSize) { this._w.ssaoRegenerate(kernelSize); }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}
SSAOPass.OUTPUT = { Default: 0, SSAO: 1, Blur: 2, Depth: 3, Normal: 4 };

export class SAOPass extends _Pass {
    constructor(scene, camera, resolution = new Vector2(256, 256)) {
        super(shimPassNew('SAOPass', [resolution?.x, resolution?.y]));
        this.scene = scene;
        this.camera = camera;
        // three.js keeps the tunables in `params` (the table's group); each
        // forwards.
        const w = this._w;
        const value = (k) => w.get(String(k));
        this.params = new Proxy({}, {
            get: (_, k) => value(k),
            set: (_, k, v) => { shimPassSet(w, 'SAOPass', 'params', String(k), v); return true; },
            has: (_, k) => value(k) !== undefined,
            ownKeys: () => shimPassGroupNames('SAOPass', 'params'),
            getOwnPropertyDescriptor: (_, k) => ({ value: value(k), writable: true, enumerable: true, configurable: true }),
        });
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}
SAOPass.OUTPUT = { Default: 0, SAO: 1, Normal: 2 };

/** three.js `GTAOPass(scene, camera, width, height, parameters, aoParameters,
 *  pdParameters)`. `parameters` (a G-buffer of one's own) is not ported. */
export class GTAOPass extends _Pass {
    constructor(scene, camera, width = 512, height = 512, parameters, aoParameters, pdParameters) {
        super(shimPassNew('GTAOPass', [width, height]));
        this.scene = scene;
        this.camera = camera;
        this.width = width;
        this.height = height;
        if (parameters?.depthTexture) {
            console.warn('GTAOPass: a G-buffer of its own is not ported; the pass renders one');
        }
        if (aoParameters !== undefined) this.updateGtaoMaterial(aoParameters);
        if (pdParameters !== undefined) this.updatePdMaterial(pdParameters);
    }
    updateGtaoMaterial(p) { shimPassApply(this._w, 'GTAOPass', 'ao', p); }
    updatePdMaterial(p) { shimPassApply(this._w, 'GTAOPass', 'pd', p); }
    setSceneClipBox(box) {
        if (box) this._w.gtaoSetSceneClipBox([box.min.x, box.min.y, box.min.z], [box.max.x, box.max.y, box.max.z]);
        else this._w.gtaoSetSceneClipBox(undefined, undefined);
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}
GTAOPass.OUTPUT = { Off: -1, Default: 0, Diffuse: 1, Depth: 2, Normal: 3, AO: 4, Denoise: 5 };

export class SSRPass extends _Pass {
    constructor({ renderer, scene, camera, width = 512, height = 512, selects, bouncing = false, groundReflector } = {}) {
        super(WebPass.ssrPass(width | 0, height | 0));
        this.renderer = renderer;
        this.scene = scene;
        this.camera = camera;
        this.groundReflector = groundReflector;
        if (selects) this.selects = selects;
        this.bouncing = bouncing;
    }
    get selective() { return Array.isArray(this.selects); }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}
SSRPass.OUTPUT = { Default: 0, SSR: 1, Beauty: 3, Depth: 4, Normal: 5, Metalness: 7 };

export class OutlinePass extends _Pass {
    constructor(resolution = new Vector2(256, 256), scene, camera, selectedObjects = []) {
        super(WebPass.outlinePass(resolution.x | 0, resolution.y | 0));
        this.renderScene = scene;
        this.renderCamera = camera;
        this.selectedObjects = selectedObjects;
    }
    // The shim's older names for the scene and camera.
    get scene() { return this.renderScene; }
    set scene(v) { this.renderScene = v; }
    get camera() { return this.renderCamera; }
    set camera(v) { this.renderCamera = v; }
    _sceneRefs() { return [[this.renderScene, this.renderCamera]]; }
}
OutlinePass.BlurDirectionX = new Vector2(1.0, 0.0);
OutlinePass.BlurDirectionY = new Vector2(0.0, 1.0);

export class SSAARenderPass extends _Pass {
    constructor(scene, camera, clearColor = 0x000000, clearAlpha = 0) {
        super(WebPass.ssaaRenderPass());
        this.scene = scene;
        this.camera = camera;
        this.clearColor = clearColor;
        this.clearAlpha = clearAlpha;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}
export class TAARenderPass extends _Pass {
    constructor(scene, camera, clearColor = 0x000000, clearAlpha = 0) {
        super(WebPass.taaRenderPass());
        this.scene = scene;
        this.camera = camera;
        this.clearColor = clearColor;
        this.clearAlpha = clearAlpha;
    }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

export class RenderPixelatedPass extends _Pass {
    constructor(pixelSize, scene, camera, options = {}) {
        super(shimPassNew('RenderPixelatedPass', [pixelSize]));
        this.scene = scene;
        this.camera = camera;
        shimPassApply(this._w, 'RenderPixelatedPass', 'options', options);
    }
    setPixelSize(pixelSize) { this.pixelSize = pixelSize; }
    _sceneRefs() { return [[this.scene, this.camera]]; }
}

export class RenderTransitionPass extends _Pass {
    constructor(sceneA, cameraA, sceneB, cameraB) {
        super(WebPass.renderTransitionPass());
        this.sceneA = sceneA;
        this.cameraA = cameraA;
        this.sceneB = sceneB;
        this.cameraB = cameraB;
    }
    setTransition(value) { this.uniforms.mixRatio.value = value; }
    useTexture(value) { this.uniforms.useTexture.value = value ? 1 : 0; }
    setTexture(value) { this.uniforms.tMixTexture.value = value; }
    setTextureThreshold(value) { this.uniforms.threshold.value = value; }
    _sceneRefs() { return [[this.sceneA, this.cameraA], [this.sceneB, this.cameraB]]; }
}
/** threers's older transition: `mixRatio` 0 shows `sceneA`, 1 `sceneB` — a
 *  RenderTransitionPass with the two swapped and no mix texture. */
export class TransitionPass extends RenderTransitionPass {
    constructor(sceneA, sceneB, camera) {
        super(sceneB, camera, sceneA, camera);
        this.useTexture(false);
    }
    get mixRatio() { return this.uniforms.mixRatio.value; }
    set mixRatio(v) { this.uniforms.mixRatio.value = v; }
}

/** AdaptiveToneMappingPass as three.js shipped it until r152. */
export class AdaptiveToneMappingPass extends _Pass {
    constructor(adaptive, resolution) {
        super(shimPassNew('AdaptiveToneMappingPass', [adaptive, resolution]));
    }
    reset() { this._w.reset(); }
    setAdaptive(adaptive) { this.adaptive = !!adaptive; }
    // three.js's setters skip a falsy value; the rate is taken positive.
    setAdaptionRate(rate) { this._set('adaptionRate', rate); }
    setMinLuminance(minLum) { this._set('minLuminance', minLum); }
    setMaxLuminance(maxLum) { this._set('maxLuminance', maxLum); }
    setAverageLuminance(avgLum) { this._set('averageLuminance', avgLum); }
    setMiddleGrey(middleGrey) { this._set('middleGrey', middleGrey); }
    _set(name, v) { shimPassSet(this._w, 'AdaptiveToneMappingPass', 'set', name, v); }
}

// ---- Helpers ----
/// three.js's `AxesHelper` / `GridHelper` / `PolarGridHelper`: line objects
/// built in Rust (`src/helpers`), mirrored as a copy of that object.
class _RustHelperObject extends Object3D {
    constructor(w, kind, type) {
        super();
        this._w = w;
        this._helperKind = kind;
        this.isLine = true;
        this.isLineSegments = true;
        this.type = type;
    }
    raycast(raycaster, intersects) { _rcCast(raycaster, this, intersects); }
    dispose() {}
    _mirrorKind() { return this._helperKind; }
    _mirrorCreate(w) {
        if (this._helperKind === 'axes') return w.createAxesHelper(this._w);
        if (this._helperKind === 'grid') return w.createGridHelper(this._w);
        return w.createPolarGridHelper(this._w);
    }
}
export class AxesHelper extends _RustHelperObject {
    constructor(size = 1) {
        super(new WebAxesHelper(size), 'axes', 'AxesHelper');
        this._isHelper = 'axes';
    }
}
export class GridHelper extends _RustHelperObject {
    constructor(size = 10, divisions = 10, color1 = 0x444444, color2 = 0x888888) {
        super(new WebGridHelper(size, divisions, color1, color2), 'grid', 'GridHelper');
        this._isHelper = 'grid';
    }
}
export class PolarGridHelper extends _RustHelperObject {
    constructor(radius = 10, segments = 16, circles = 8) {
        super(new WebPolarGridHelper(radius, segments, circles), 'polar', 'PolarGridHelper');
        this._isHelper = 'polar';
    }
}

// ---- Extras ----
/// three.js's `SimplexNoise` (examples/jsm/math): the permutation is drawn
/// from `r.random()` here, exactly as three.js draws it, and the noise is
/// computed by `WebThreeSimplexNoise` (src/extras/three_simplex_noise.rs).
export class SimplexNoise {
    constructor(r = Math) {
        const draws = new Float64Array(256);
        for (let i = 0; i < 256; i++) draws[i] = r.random();
        this._w = new WebThreeSimplexNoise(shimSimplexPermutation(draws));
    }
    noise(x, y) { return this._w.noise(x, y); }
    noise3d(x, y, z) { return this._w.noise3d(x, y, z); }
    noise4d(x, y, z, w) { return this._w.noise4d(x, y, z, w); }
}
export class Octree {
    constructor(bb, maxDepth = 8, maxPoints = 8) {
        this._w = new WebOctree(bb._w, maxDepth, maxPoints);
    }
    insert(p) { this._w.insert(p._w()); }
}
export const MarchingCubes = class { constructor() { this._w = new WebMarchingCubes(); } };

// ---- Alt renderers ----
export class CSS2DRenderer {
    constructor() {
        this._w = new WebCss2dRenderer(800, 600);
        this.domElement = (typeof document !== 'undefined') ? document.createElement('div') : null;
    }
    setSize(w, h) { this._w = new WebCss2dRenderer(w, h); }
}
// three.js's SVGRenderer draws into an `<svg>` element you append to the page,
// the same way WebGLRenderer draws into a canvas — so `domElement` and
// `render()` are the whole of how you turn it on. Without them the renderer can
// only hand back a string, which is an export path and not a renderer.
export class SVGRenderer {
    constructor() {
        this._w = new WebSvgRenderer(800, 600);
        this.domElement = (typeof document !== 'undefined')
            ? document.createElementNS('http://www.w3.org/2000/svg', 'svg')
            : null;
        this.autoClear = true;
        this.info = { render: { vertices: 0, faces: 0 } };
        this._applySize(800, 600);
    }

    setSize(w, h) {
        // Resize in place. Rebuilding the renderer here would silently throw
        // away every option set before it, which is the sort of thing that only
        // shows up as "my SVG lost its background" much later.
        this._w.setSize(w, h);
        this._applySize(w, h);
    }

    _applySize(w, h) {
        if (!this.domElement) return;
        this.domElement.setAttribute('width', String(w));
        this.domElement.setAttribute('height', String(h));
        this.domElement.setAttribute('viewBox', `0 0 ${w} ${h}`);
    }

    /// Draw into `domElement`. The markup is a whole `<svg>` document, so its
    /// children and attributes are transplanted onto the live element rather
    /// than nesting one document inside another.
    render(scene, camera) {
        const markup = this.renderToString(scene, camera);
        [this.info.render.faces, this.info.render.vertices] = shimSvgRenderInfo(markup);
        if (!this.domElement) return markup;
        // The body through the HTML parser, which reads SVG as foreign content
        // in about a third of the XML parser's time, straight into place
        // rather than parsed aside and moved node by node; the `<svg>` tag's
        // attributes copied only when they change (a resize).
        const gt = markup.indexOf('>');
        const close = markup.lastIndexOf('</svg>');
        if (markup.startsWith('<svg') && gt >= 0 && close > gt && 'innerHTML' in this.domElement) {
            const head = markup.slice(0, gt + 1);
            if (head !== this._head) {
                this._head = head;
                const tag = new DOMParser().parseFromString(`${head}</svg>`, 'image/svg+xml').documentElement;
                for (const attr of Array.from(tag.attributes)) { // glue: marshal
                    this.domElement.setAttribute(attr.name, attr.value);
                }
            }
            const body = markup.slice(gt + 1, close);
            if (this.autoClear) this.domElement.innerHTML = body;
            else this.domElement.insertAdjacentHTML('beforeend', body);
            return markup;
        }
        if (this.autoClear) this.clear();
        const parsed = new DOMParser().parseFromString(markup, 'image/svg+xml').documentElement;
        for (const attr of Array.from(parsed.attributes)) { // glue: marshal
            this.domElement.setAttribute(attr.name, attr.value);
        }
        this.domElement.append(...Array.from(parsed.childNodes));
        return markup;
    }

    /// The document as markup, for writing to a file or embedding directly.
    ///
    /// Pushes the scene graph and camera into wasm first, exactly as
    /// `WebGLRenderer.render` does. Without it the renderer draws whatever pose
    /// was last uploaded, so moving a mesh or the camera from JavaScript would
    /// change nothing and the picture would simply look stuck.
    renderToString(scene, camera) {
        scene._syncTransforms?.(camera);
        if (!camera?._orbitControlled) camera._sync?.();
        if (camera?._orbitControlled && camera.zoom != null) camera._w?.setZoom?.(camera.zoom);
        this._syncBackground(scene);
        const markup = this._w.renderToString(scene._w, camera._w);
        _lodReadBack(scene._graph);
        return markup;
    }

    /// Take the background from the scene, the way three.js reads it.
    ///
    /// `Scene.background` is stored unconverted, because WebGL's clear colour
    /// is written verbatim and three.js's `Color.r/g/b` are raw bytes over 255.
    /// This renderer works in linear light and encodes to sRGB on the way out,
    /// so handing it those same numbers renders `#101820` as a far lighter
    /// `#475663`. Round-tripping the authored hex through `setClearColor`,
    /// which decodes it, is what makes the document come out the colour that
    /// was asked for.
    _syncBackground(scene) {
        if (this._clearColorSet) return;
        const hex = _clearColorHex(scene?._background);
        if (hex == null || hex === this._sceneBackgroundHex) return;
        this._sceneBackgroundHex = hex;
        this._w.setClearColor(hex >>> 0, scene._backgroundAlpha ?? 1);
    }

    clear() {
        this.domElement?.replaceChildren();
    }

    // ---- three.js SVGRenderer surface ----

    /// `0xRRGGBB` or a `Color`, plus an alpha. Overrides `scene.background`.
    setClearColor(color, alpha = 1) {
        const hex = _clearColorHex(color);
        if (hex == null) return;
        // An explicit colour wins over the scene's from here on.
        this._clearColorSet = true;
        this._w.setClearColor(hex >>> 0, alpha);
    }
    /// Decimal places kept on coordinates. `null` restores the default.
    setPrecision(precision) { this._w.setPrecision(precision == null ? 2 : precision); }
    /// three.js's coarse/fine switch. 'low' drops the curves and the seam
    /// hairline, which is most of what makes a document big.
    setQuality(quality) {
        const low = quality === 'low';
        this._w.setCurveTolerance(low ? 0 : 0.15);
        this._w.setSeamStroke(low ? 0 : 0.8);
        this._w.setPrecision(low ? 1 : 2);
    }
    /// No-op: an SVG has no pixels to scale. Present so a three.js render loop
    /// that sets it does not throw.
    setPixelRatio(_) {}

    // ---- threers extras ----

    /// 0 lit (default), 1 flat material colour, 2 wireframe.
    setShading(mode) { this._w.setShading(mode); }
    /// Match the WebGL renderer's tone mapping so the two agree on colour.
    /// three.js constants: 0 NoToneMapping, 1 Linear, 4 ACESFilmic, 6 AgX, 7 Neutral.
    setToneMapping(mode, exposure = 1) { this._w.setToneMapping(mode, exposure); }
    /// Draw the background rect at all. Off gives a transparent document.
    setBackground(on) { this._w.setBackground(!!on); }
    setCullBackfaces(on) { this._w.setCullBackfaces(!!on); }
    /// Hairline per face, in pixels, that hides SVG's anti-aliasing seams.
    setSeamStroke(px) { this._w.setSeamStroke(px); }
    /// Bend edges onto the real surface past this pixel error. 0 keeps every
    /// edge straight.
    setCurveTolerance(px) { this._w.setCurveTolerance(px); }
    /// Split faces too deep for one depth to sort. 0 disables.
    setDepthSplit(tolerance) { this._w.setDepthSplit(tolerance); }
    setSort(on) { this._w.setSort(!!on); }
}

// ---- Stats ----
export class Stats {
    constructor() { this._w = new WebStats(); this.dom = (typeof document !== 'undefined') ? document.createElement('div') : null; }
    begin() { this._w.begin(); }
    end() { this._w.end(); }
    update() { this.end(); this.begin(); }
    get fps() { return this._w.fps; }
}

// ---- Raycaster ----
// three.js r165's `Raycaster` over the Rust one (`src/core/raycaster.rs`).
// The walk is three.js's `intersect`: each object's layers are tested against
// the raycaster's and its own `raycast` is called — so code that replaces an
// object's `raycast` is honoured as in three.js, and a `false` return stops
// the descent — and then its children, when recursive. Visibility is not
// consulted, as in three.js. The built-in kinds' `raycast` (Mesh,
// SkinnedMesh, InstancedMesh, Line, LineSegments, LineLoop, Points, Sprite)
// do not cast there: they put the object's node on the cast's batch, and one
// Rust call per scene graph casts the batch — morph targets, skinning,
// instances, groups and material arrays, draw ranges, line thresholds,
// sprites and three-mesh-bvh's `boundsTree` all handled there — after the
// graphs involved are synced. Hits come back three.js-shaped, plus the
// threers `polygonIndex` and `barycoord` on triangle hits.
//
// Rust casts in f32 where three.js uses f64: distances, points, uvs and
// normals agree to f32 precision (relative error ~1e-6 of the scene's
// extent), not bit for bit.

/// A built-in kind's cast: onto the raycaster's batch (inside
/// `intersectObject(s)`), else cast now. `firstOnly` keeps only the
/// object's nearest hit (three-mesh-bvh's `firstHitOnly`); `remap` edits
/// each hit before it lands in `intersects`.
function _rcCast(raycaster, obj, intersects, firstOnly = false, remap = null) {
    if (typeof raycaster?._beginBatch !== 'function') {
        // A raycaster-shaped object (three.js code builds them): cast with a real one.
        const rc = new Raycaster(raycaster?.ray?.origin, raycaster?.ray?.direction, raycaster?.near ?? 0, raycaster?.far ?? Infinity);
        if (raycaster?.params) rc.params = raycaster.params;
        if (raycaster?.camera) rc.camera = raycaster.camera;
        if (raycaster?.layers) rc.layers.mask = raycaster.layers.mask;
        raycaster = rc;
    }
    if (raycaster._batch) {
        _rcEnqueue(raycaster._batch, obj, intersects, firstOnly, remap);
        return;
    }
    const batch = raycaster._beginBatch();
    try {
        _rcEnqueue(batch, obj, intersects, firstOnly, remap);
        raycaster._castBatch(batch);
    } finally {
        raycaster._batch = batch.outer;
    }
}
function _rcEnqueue(batch, obj, intersects, firstOnly, remap) {
    const root = _mirrorRoot(obj);
    if (!batch.synced.has(root)) {
        batch.synced.add(root);
        _mirrorSync(root);
    }
    obj._rcPrepare?.();
    const m = obj._m;
    if (!m || m.kind === 'group') return;
    let e = batch.graphs.get(m.graph);
    if (!e) batch.graphs.set(m.graph, e = { ids: [], first: [], worlds: [], entries: new Map() });
    e.ids.push(m.id);
    e.first.push(firstOnly ? 1 : 0);
    // three.js casts against `matrixWorld` as it stands — not updated here.
    for (const v of obj.matrixWorld.elements) e.worlds.push(v);
    e.entries.set(m.id, { obj, intersects, remap });
}
/// A Rust hit as three.js reports it for `obj`'s kind.
function _rcRecord(raw, obj) {
    const p = raw.point;
    const hit = { distance: raw.distance, point: new Vector3(p.x, p.y, p.z), object: obj };
    if (obj.isPoints) {
        hit.distanceToRay = raw.distanceToRay;
        hit.index = raw.index;
        hit.face = null;
    } else if (obj.isLine) {
        hit.index = raw.index;
        hit.face = null;
        hit.faceIndex = null;
    } else {
        // A surface: a mesh's hit has a face (and what Rust found of the
        // rest), a sprite's only its uv.
        const f = raw.face;
        if (raw.uv) hit.uv = new Vector2(raw.uv.x, raw.uv.y);
        if (raw.uv1) hit.uv1 = new Vector2(raw.uv1.x, raw.uv1.y);
        if (raw.normal) hit.normal = new Vector3(raw.normal.x, raw.normal.y, raw.normal.z);
        hit.face = f ? { a: f.a, b: f.b, c: f.c, normal: new Vector3(f.normal.x, f.normal.y, f.normal.z), materialIndex: f.materialIndex } : null;
        if (f) hit.faceIndex = raw.faceIndex;
        if (raw.instanceId !== undefined) hit.instanceId = raw.instanceId;
        // threers extensions.
        if (f) hit.polygonIndex = raw.polygonIndex ?? null;
        if (raw.barycoord) hit.barycoord = new Vector3(raw.barycoord.x, raw.barycoord.y, raw.barycoord.z);
    }
    return hit;
}

/// three.js r165 `Raycaster`, casting in Rust (see above).
export class Raycaster {
    constructor(origin, direction, near = 0, far = Infinity) {
        this.ray = new Ray(origin, direction);
        this.near = near;
        this.far = far;
        this.camera = null;
        this.layers = new Layers();
        this._w = new WebRaycaster();
        // The thresholds' defaults are Rust's.
        this.params = { Mesh: {}, Line: { threshold: this._w.lineThreshold }, LOD: {}, Points: { threshold: this._w.pointsThreshold }, Sprite: {} };
        /// three-mesh-bvh: a mesh with a `boundsTree` reports only its nearest
        /// hit (needs `acceleratedRaycast` installed, as in three.js).
        this.firstHitOnly = false;
        // three.js's rule: invisible objects are hit.
        this._w.includeInvisible = true;
        this._batch = null;
    }
    /// The direction is assumed normalised, as in three.js.
    set(origin, direction) {
        this.ray.set(origin, direction);
        return this;
    }
    /// three.js `setFromCamera`, from the camera's `matrixWorld` and
    /// `projectionMatrixInverse` (in Rust). The camera's world matrix is
    /// brought up to date first — the shim's cameras are posed from it.
    setFromCamera(coords, camera) {
        const ortho = camera?.isOrthographicCamera === true;
        if (!ortho && camera?.isPerspectiveCamera !== true) {
            console.error('THREE.Raycaster: Unsupported camera type: ' + camera?.type);
            return this;
        }
        camera.updateWorldMatrix(true, false);
        this._w.setFromCameraMatrices(coords.x, coords.y, Float32Array.from(camera.matrixWorld.elements),
            Float32Array.from(camera.projectionMatrixInverse.elements), ortho, camera.near, camera.far);
        const r = this._w.rayArray();
        this.ray.origin.set(r[0], r[1], r[2]);
        this.ray.direction.set(r[3], r[4], r[5]);
        this.camera = camera;
        return this;
    }
    /// three.js `setFromXRController`: from the controller's position along its -Z.
    setFromXRController(controller) {
        controller.updateWorldMatrix(true, false);
        const m = new Matrix4().extractRotation(controller.matrixWorld);
        this.ray.origin.setFromMatrixPosition(controller.matrixWorld);
        this.ray.direction.set(0, 0, -1).applyMatrix4(m);
        return this;
    }
    intersectObject(object, recursive = true, intersects = []) {
        return this.intersectObjects([object], recursive, intersects);
    }
    /// three.js's `intersect` walk, in Rust: each object passing the layer
    /// test has its `raycast` called, and its children walked (when
    /// `recursive`) unless that returned false. Then the hits in distance order.
    intersectObjects(objects, recursive = true, intersects = []) {
        const batch = this._beginBatch();
        const nodes = Array.from(objects);
        const walk = new WebTreeWalk(nodes.length, recursive === true);
        try {
            for (let i = walk.next(); i >= 0; i = walk.next()) { // glue: marshal
                const o = nodes[i];
                const result = walk.layersPass(o?.layers?.mask, this.layers.mask) ? o?.raycast?.(this, intersects) : undefined;
                const kids = o?.children ?? [];
                walk.visit(kids.length, result !== false, false);
                nodes.push(...kids);
            }
            this._castBatch(batch);
        } finally {
            this._batch = batch.outer;
            walk.free();
        }
        const distances = new Float64Array(intersects.length);
        for (let i = 0; i < intersects.length; i++) distances[i] = intersects[i].distance;
        const hits = intersects.slice();
        const order = shimDistanceOrder(distances);
        for (let i = 0; i < order.length; i++) intersects[i] = hits[order[i]];
        return intersects;
    }
    _beginBatch() {
        const batch = { outer: this._batch, synced: new Set(), graphs: new Map() };
        this._batch = batch;
        return batch;
    }
    /// The ray, range, thresholds and camera, then one Rust cast per graph.
    _castBatch(batch) {
        if (!batch.graphs.size) return;
        const w = this._w, o = this.ray.origin, d = this.ray.direction;
        w.setRay(o.x, o.y, o.z, d.x, d.y, d.z);
        w.near = this.near;
        w.far = this.far;
        w.setLineThreshold(this.params.Line?.threshold ?? 1);
        w.setPointsThreshold(this.params.Points?.threshold ?? 1);
        const cam = this.camera;
        if (cam?.matrixWorld) {
            cam.updateWorldMatrix?.(true, false);
            w.setCameraMatrices(Float32Array.from(cam.matrixWorld.elements), cam.isPerspectiveCamera === true);
        } else {
            w.setCameraMatrices(undefined, false);
        }
        for (const [graph, e] of batch.graphs) { // glue: marshal
            const hits = w.intersectEach(graph.w, new Float64Array(e.ids), new Uint8Array(e.first), new Float32Array(e.worlds));
            // Every hit is of an object cast, so has its entry.
            for (const raw of hits) { // glue: marshal
                const entry = e.entries.get(raw.objectId);
                const hit = _rcRecord(raw, entry.obj);
                entry.remap?.(hit);
                entry.intersects.push(hit);
            }
        }
    }
}
/// For web/mesh-bvh-impl.js's `acceleratedRaycast`: the built-in cast, with
/// three-mesh-bvh's per-mesh `firstHitOnly`.
export const _meshRaycastInternals = Object.freeze({ cast: _rcCast });

// ---- Clock ----
export class Clock {
    constructor() { this._w = new WebClock(); }
    getDelta() { return this._w.getDelta(); }
    getElapsedTime() { return this._w.getElapsedTime(); }
}

// ---- Scene ----
/// three.js `Scene`: the root of a wasm scene graph. Its children, and theirs,
/// are mirrored into `_w` (see the scene-graph notes at `Object3D`); a render
/// or raycast syncs it, and so does `updateMatrixWorld()` / `_syncNow()`.
export class Scene extends Object3D {
    constructor() {
        super();
        this.isScene = true;
        this.type = 'Scene';
        this._w = new WebScene();
        this._graph = new _SceneGraph(this._w, this);
        this._m = { graph: this._graph, handle: this._graph.root, id: this._graph.rootId, kind: 'scene', parentId: undefined, childIds: null };
        this._background = null;
        this._backgroundAlpha = 1;
        this._fog = null;
        this._environment = null;
        this.backgroundBlurriness = 0;
        this.backgroundIntensity = 1;
        this.environmentIntensity = 1;
        this.overrideMaterial = null;
    }
    set environment(env) {
        this._environment = env;
        this._bindEnvironment(env);
        // A cube whose images arrive later (`CubeTextureLoader`) binds again
        // when they do, through the texture's re-bind list.
        if (env && !env._cubeRTId) {
            const slots = env._boundIn ??= new Map();
            const ref = this._wref ??= new WeakRef(this);
            slots.set(`environment:${this.uuid ?? ''}`, {
                ref, key: 'environment', bind: (t) => this._bindEnvironment(t),
            });
        }
    }
    _bindEnvironment(env) {
        const cubeRTId = env?._cubeRTId;
        this._w[shimEnvironmentMethod(!!cubeRTId, !!env?._w)](cubeRTId || env?._w);
    }
    get environment() { return this._environment; }
    // three.js `scene.environmentIntensity` (default 1).
    get environmentIntensity() { return this._environmentIntensity ?? 1; }
    set environmentIntensity(v) {
        this._environmentIntensity = Number(v);
        this._w.setEnvironmentIntensity(this._environmentIntensity);
    }
    // three.js `scene.environmentRotation`, an Euler edited in place: pushed
    // before each render when it moved.
    get environmentRotation() { return this._environmentRotation ??= new Euler(0, 0, 0); }
    set environmentRotation(e) { this._environmentRotation = e; }
    _syncEnvironmentRotation() {
        const e = this._environmentRotation;
        if (!e) return;
        const last = this._envRotSynced;
        if (last && last[0] === e.x && last[1] === e.y && last[2] === e.z && last[3] === e.order) return;
        this._envRotSynced = [e.x, e.y, e.z, e.order];
        this._w.setEnvironmentRotation(e.x, e.y, e.z, e.order ?? 'XYZ');
    }
    set fog(f) {
        this._fog = f;
        this._fogState = _sceneFogState(f);
        if (!f) { this._w.setFog(new WebColor(1, 1, 1), 1, 1000, 0, 0); return; }
        // Linear Fog: { color, near, far } → mode 1
        // FogExp2:    { color, density }   → mode 2
        const c = f.color || new Color(0xffffff);
        const wc = new WebColor(c.r, c.g, c.b);
        if (f.isFogExp2) this._w.setFog(wc, 0, 0, f.density ?? 0, 2);
        else             this._w.setFog(wc, f.near ?? 1, f.far ?? 1000, 0, 1);
    }
    get fog() { return this._fog; }
    set background(c) {
        this._background = c;
        // The renderer takes the background in linear light, like every other
        // colour, and encodes it for the canvas — three.js's WebGLBackground
        // does the same conversion before `gl.clearColor`. So hand it the
        // linear WebColor (`fromHex` decodes), and `0x20262c` lands on the
        // canvas as `#20262c` on an sRGB or a plain `bgra8unorm` canvas alike.
        this._w.background = _color(c);
        this._backgroundState = c?.isColor ? [c.r, c.g, c.b] : null;
    }
    get background() { return this._background; }
    /// three.js reads `scene.fog` and a Color `scene.background` every frame,
    /// so a change made in place after they were set (`fog.color.setHex`,
    /// `fog.near = …`, `background.lerp(…)`) reaches wasm here, before each
    /// render.
    _syncColors() {
        const fog = _sceneFogState(this._fog);
        if (fog ? !_sameNumbers(this._fogState, fog) : this._fogState != null) this.fog = this._fog;
        const bg = this._background;
        if (bg?.isColor && !_sameNumbers(this._backgroundState, [bg.r, bg.g, bg.b])) this.background = bg;
    }
    set backgroundAlpha(a) {
        this._backgroundAlpha = Number(a);
        if (this._w.setBackgroundAlpha) this._w.setBackgroundAlpha(this._backgroundAlpha);
    }
    get backgroundAlpha() { return this._backgroundAlpha != null ? this._backgroundAlpha : 1; }
    /// Push every pending change of this scene's graph to wasm.
    _syncNow() { _mirrorSyncScene(this); return this; }
    /// Older callers' name for `_syncNow` (the camera argument is unused: the
    /// layers are the camera's own, in Rust).
    _syncTransforms(_camera) { _mirrorSyncScene(this); }
    /// three.js `updateMatrixWorld`, then a sync of the wasm graph.
    updateMatrixWorld(force) {
        super.updateMatrixWorld(force);
        _mirrorSyncScene(this);
    }
    _mirrorTransform(w, h, m) {
        super._mirrorTransform(w, h, m);
        w.setMatrixWorldAutoUpdate(h, this.matrixWorldAutoUpdate !== false);
    }
    copy(source, recursive) {
        super.copy(source, recursive);
        if (source.background !== null) this.background = source.background.clone?.() ?? source.background;
        if (source.environment !== null) this.environment = source.environment;
        if (source.fog !== null) this.fog = source.fog.clone?.() ?? source.fog;
        this.backgroundBlurriness = source.backgroundBlurriness;
        this.backgroundIntensity = source.backgroundIntensity;
        this.overrideMaterial = source.overrideMaterial;
        return this;
    }
}

// ---- Cameras ----
/// three.js `Camera`: an Object3D looking down its -Z, with the projection
/// matrices three.js keeps. The wasm camera (`_w`) draws from the camera's
/// world matrix (`_sync`), so a camera can be parented, rotated or animated
/// like any object.
export class Camera extends Object3D {
    constructor() {
        super();
        this.isCamera = true;
        this.type = 'Camera';
        this.matrixWorldInverse = new Matrix4();
        this.projectionMatrix = new Matrix4();
        this.projectionMatrixInverse = new Matrix4();
        this.coordinateSystem = 2000; // WebGLCoordinateSystem
        /// Where `lookAt` last aimed it (world space) — read by controls that
        /// orbit a target.
        this._lookAt = new Vector3();
    }
    copy(source, recursive) {
        super.copy(source, recursive);
        this.matrixWorldInverse.copy(source.matrixWorldInverse);
        this.projectionMatrix.copy(source.projectionMatrix);
        this.projectionMatrixInverse.copy(source.projectionMatrixInverse);
        this.coordinateSystem = source.coordinateSystem;
        if (source._lookAt) this._lookAt.copy(source._lookAt);
        return this;
    }
    getWorldDirection(target = new Vector3()) { return super.getWorldDirection(target).negate(); }
    updateMatrixWorld(force) {
        super.updateMatrixWorld(force);
        this.matrixWorldInverse.copy(this.matrixWorld).invert();
    }
    updateWorldMatrix(updateParents, updateChildren) {
        super.updateWorldMatrix(updateParents, updateChildren);
        this.matrixWorldInverse.copy(this.matrixWorld).invert();
    }
    clone() { return new this.constructor().copy(this); }
    /// Pose the wasm camera from this camera's world matrix (and layers).
    _sync() {
        if (!this._w) return;
        this.updateWorldMatrix(true, false);
        this._w.setMatrixWorld(Float32Array.from(this.matrixWorld.elements));
        this._w.setLayersMask?.(this.layers.mask >>> 0);
        if (this.focus != null) this._w.setFocusDistance?.(this.focus);
        // Read live, as three.js's LOD reads it (no updateProjectionMatrix).
        if (this.zoom != null) this._w.setZoom?.(this.zoom);
    }
}

/// three.js r165 `PerspectiveCamera` (plus the cinematic extras the wasm
/// camera has: `focus`, `filmOffset` as a lens shift).
export class PerspectiveCamera extends Camera {
    constructor(fov = 50, aspect = 1, near = 0.1, far = 2000) {
        super();
        this.isPerspectiveCamera = true;
        this.type = 'PerspectiveCamera';
        this._w = WebCamera.perspective(fov, aspect, near, far);
        this._fov = fov;
        this.zoom = 1;
        this.near = near;
        this.far = far;
        this.focus = 10;
        this.aspect = aspect;
        this.view = null;
        this.filmGauge = 35;
        this.filmOffset = 0;
        // threers's own: the settings of a physical camera, for getExposure(),
        // getEv100() and getApertureRadius(). They change nothing by themselves.
        this.fStop = 8;
        this.shutterSpeed = 0.016666666666666666; // 1/60 s
        this.iso = 100;
        this.updateProjectionMatrix();
    }
    get fov() { return this._fov; }
    set fov(v) {
        this._fov = Number(v);
        this._w.setFov?.(this._fov);
    }
    copy(source, recursive) {
        super.copy(source, recursive);
        this.fov = source.fov;
        this.zoom = source.zoom;
        this.near = source.near;
        this.far = source.far;
        this.focus = source.focus;
        this.aspect = source.aspect;
        this.view = source.view === null ? null : Object.assign({}, source.view);
        this.filmGauge = source.filmGauge;
        this.filmOffset = source.filmOffset;
        this.fStop = source.fStop;
        this.shutterSpeed = source.shutterSpeed;
        this.iso = source.iso;
        this.updateProjectionMatrix();
        return this;
    }
    /// threers's own: the exposure value at ISO 100 of `fStop`, `shutterSpeed`
    /// (seconds) and `iso`.
    getEv100() { return shimEv100(this.fStop, this.shutterSpeed, this.iso); }
    /// threers's own: the factor from scene luminance in cd/m² to the image's
    /// linear value (1 where the sensor saturates) — `renderer.toneMappingExposure`
    /// for a scene lit in physical units.
    getExposure() { return shimExposure(this.fStop, this.shutterSpeed, this.iso); }
    /// threers's own: the aperture's radius, focal length / 2N, in millimetres.
    getApertureRadius() { return shimApertureRadius(this.getFocalLength(), this.fStop); }
    setFocalLength(focalLength) {
        this.fov = shimFovFromFocalLength(focalLength, this.getFilmHeight());
        this.updateProjectionMatrix();
    }
    getFocalLength() { return shimFocalLength(this.fov, this.getFilmHeight()); }
    getEffectiveFOV() { return shimEffectiveFov(this.fov, this.zoom); }
    getFilmWidth() { return shimFilmWidth(this.filmGauge, this.aspect); }
    getFilmHeight() { return shimFilmHeight(this.filmGauge, this.aspect); }
    setViewOffset(fullWidth, fullHeight, x, y, width, height) {
        this.aspect = shimViewAspect(fullWidth, fullHeight);
        this.view = Object.assign(this.view ?? {}, { enabled: true, fullWidth, fullHeight, offsetX: x, offsetY: y, width, height });
        this.updateProjectionMatrix();
    }
    clearViewOffset() {
        if (this.view !== null) this.view.enabled = false;
        this.updateProjectionMatrix();
    }
    /// three.js's frustum (zoom, view offset, film offset) into
    /// `projectionMatrix`; the wasm camera takes fov, aspect, near/far and the
    /// film offset as a lens shift.
    updateProjectionMatrix() {
        const m = shimPerspectiveProjection(this.fov, this.aspect, this.near, this.far, this.zoom,
            this.filmGauge, this.filmOffset, _viewOffsetArgs(this.view));
        this.projectionMatrix.fromArray(m);
        this.projectionMatrixInverse.fromArray(m, 16);
        this._w.setAspect(this.aspect);
        this._w.setFov?.(this._fov);
        this._w.setFrustum?.(0, 0, 0, 0, this.near, this.far, this.zoom);
        if (typeof this._w.setShift === 'function') {
            this._w.setShift(m[32], 0);
        }
        // A view offset moves and crops the frustum in ways fov, aspect and
        // the lens shift don't carry: the wasm camera takes this matrix whole.
        // Cleared only when set here (a Reflector sets its own).
        if (this.view?.enabled && this._w.setProjectionOverride) {
            this._w.setProjectionOverride(Float32Array.from(m.slice(0, 16)));
            this._wholeProjection = true;
        } else if (this._wholeProjection) {
            this._w.clearProjectionOverride?.();
            this._wholeProjection = false;
        }
        return this;
    }
}

/// three.js r165 `OrthographicCamera`.
export class OrthographicCamera extends Camera {
    constructor(left = -1, right = 1, top = 1, bottom = -1, near = 0.1, far = 2000) {
        super();
        this.isOrthographicCamera = true;
        this.type = 'OrthographicCamera';
        this._w = WebCamera.orthographic(left, right, top, bottom, near, far);
        this.zoom = 1;
        this.view = null;
        this.left = left;
        this.right = right;
        this.top = top;
        this.bottom = bottom;
        this.near = near;
        this.far = far;
        this.updateProjectionMatrix();
    }
    copy(source, recursive) {
        super.copy(source, recursive);
        this.left = source.left; this.right = source.right; this.top = source.top; this.bottom = source.bottom;
        this.near = source.near; this.far = source.far; this.zoom = source.zoom;
        this.view = source.view === null ? null : Object.assign({}, source.view);
        this.updateProjectionMatrix();
        return this;
    }
    setViewOffset(fullWidth, fullHeight, x, y, width, height) {
        this.view = Object.assign(this.view ?? {}, { enabled: true, fullWidth, fullHeight, offsetX: x, offsetY: y, width, height });
        this.updateProjectionMatrix();
    }
    clearViewOffset() {
        if (this.view !== null) this.view.enabled = false;
        this.updateProjectionMatrix();
    }
    updateProjectionMatrix() {
        const m = shimOrthographicProjection(this.left, this.right, this.top, this.bottom, this.near, this.far,
            this.zoom, _viewOffsetArgs(this.view));
        this.projectionMatrix.fromArray(m);
        this.projectionMatrixInverse.fromArray(m, 16);
        this._w.setFrustum?.(m[32], m[33], m[34], m[35], this.near, this.far, 1);
        return this;
    }
}

/// A camera's `view` for `shimPerspectiveProjection` / `shimOrthographicProjection`:
/// `[fullWidth, fullHeight, offsetX, offsetY, width, height]` while enabled,
/// else empty.
function _viewOffsetArgs(view) {
    return view?.enabled ? [view.fullWidth, view.fullHeight, view.offsetX, view.offsetY, view.width, view.height] : [];
}

// ---- Renderer ----
/// The background a `scene.background = null` scene gets from wasm
/// (`Scene::new`), restored when a clear colour stops applying.
const _DEFAULT_SCENE_BACKGROUND = 0x111111;
/// `0xRRGGBB` from a three.js colour argument — hex number, CSS string or
/// `Color` — or null. Hex rather than r/g/b because the shim's `Color` keeps
/// authored bytes, and the hex round-trip is what decodes them to linear.
function _clearColorHex(color) {
    if (typeof color === 'string') return new Color(color).getHex();
    if (typeof color?.getHex === 'function') return shimClearColorHex(color.getHex()) ?? null;
    if (typeof color === 'number') return shimClearColorHex(color) ?? null;
    if (!color || typeof color !== 'object' || !('r' in color)) return null;
    return shimClearColorRgbHex(Number(color.r), Number(color.g), Number(color.b));
}
/// three.js clipping, resolved to the one world-space plane threers clips an
/// object by (`Object3D::clip_plane`, discarded per fragment in every colour
/// pass): `renderer.clippingPlanes` apply to every object, a material's
/// `clippingPlanes` to its own objects when `renderer.localClippingEnabled`.
/// Planes are re-read every frame — three.js does, and apps move a section
/// plane by assigning `plane.constant` without telling anyone.
///
/// One plane per object: with more, the renderer's first (else the
/// material's first) is used and a warning says so once. `clipIntersection`
/// only matters with several planes, so it is not consulted.
let _clipWarned = false;
function _clipPlaneOf(renderer, o) {
    const mat = Array.isArray(o.material) ? o.material[0] : o.material;
    const local = renderer.localClippingEnabled && mat?.clippingPlanes?.length ? mat.clippingPlanes : null;
    const global = renderer.clippingPlanes?.length ? renderer.clippingPlanes : null;
    if (!local && !global) return null;
    const planes = [...(global ?? []), ...(local ?? [])];
    if (planes.length > 1 && !_clipWarned) {
        _clipWarned = true;
        console.warn('[threers] one clipping plane per object is applied; the others are ignored');
    }
    return planes[0];
}
function _syncClipPlane(renderer, o) {
    const m = o._m;
    if (!m || typeof m.graph.w.setObjectClipPlane !== 'function') return;
    const p = _clipPlaneOf(renderer, o);
    const s = m.clip;
    if (!p) {
        if (s) m.graph.w.setObjectClipPlane(m.handle, 0, 0, 0, 0, false);
        m.clip = null;
        return;
    }
    const n = p.normal;
    if (s && s[0] === n.x && s[1] === n.y && s[2] === n.z && s[3] === p.constant) return;
    m.clip = [n.x, n.y, n.z, p.constant];
    m.graph.w.setObjectClipPlane(m.handle, n.x, n.y, n.z, p.constant, true);
}

/// The live renderers (the wasm ones), so `geometry.dispose()` and
/// `texture.dispose()` can free GPU memory on each.
const _liveRenderers = new Set();
function _forEachRenderer(fn) {
    for (const w of _liveRenderers) {
        try { fn(w); } catch (e) { console.warn('[threers] dispose:', e); }
    }
}

/// A WebGPU canvas never hands out a WebGL2 context: a fresh copy of
/// `canvas`, in its place in the page, for the fallback. Null for an
/// `OffscreenCanvas` (its context came from the page and cannot be remade
/// here) or a canvas outside the document.
function _replaceCanvas(canvas) {
    if (typeof HTMLCanvasElement === 'undefined' || !(canvas instanceof HTMLCanvasElement) || !canvas.parentNode) return null;
    const fresh = canvas.cloneNode(false);
    canvas.replaceWith(fresh);
    return fresh;
}

export class WebGLRenderer {
    constructor() {
        throw new Error("Use 'await WebGLRenderer.create(canvas)' (async on wasm).");
    }
    /// three.js `new WebGLRenderer(parameters)`, async: `create(canvas,
    /// parameters)` or `create({ canvas, antialias, … })`. `antialias`
    /// (default false, as in three.js) turns on 4× MSAA.
    ///
    /// The canvas may be an `OffscreenCanvas`, to render in a worker. threers
    /// parameters:
    /// - `backend`: `'auto'` (default: WebGPU, else WebGL2 where the build
    ///   has it), `'webgpu'` or `'webgl2'` (the fallback on a browser that
    ///   has WebGPU, with no need to hide `navigator.gpu`).
    /// - `lazy`: build pipelines when first drawn, so `create` returns sooner;
    ///   `await renderer.compileAsync(scene, camera)` while a loading state shows.
    ///   Unset: eager on WebGPU; lazy on WebGL2, whose shader compiles block
    ///   the thread.
    /// - `uploadBudget`: bytes of new geometry one render uploads (see the
    ///   `uploadBudget` property).
    /// - `trackTimestamp`: as three.js's WebGPU renderer, GPU time in
    ///   `info.render.gpuMs` and `shadowGpuMs`; off by default.
    ///
    /// With `'auto'`, a WebGPU adapter that then fails to give a device has
    /// already claimed the canvas for WebGPU; the canvas is replaced with a
    /// fresh copy for WebGL2 (`renderer.domElement` is the new one), unless
    /// `fallback: false`.
    static async create(canvasOrParameters, parameters = {}) {
        let canvas = canvasOrParameters;
        // A parameters object rather than a canvas: no size of its own.
        if (canvasOrParameters && typeof canvasOrParameters === 'object' && !('width' in canvasOrParameters)) {
            parameters = canvasOrParameters;
            canvas = parameters.canvas;
        }
        parameters = parameters ?? {};
        if (!_wasmReady) await initThreers();
        const backend = parameters.backend ?? 'auto';
        // Eager (`lazy` false) builds every built-in pipeline inside `create`.
        // WebGL2 compiles shaders synchronously and slowly: in Safari, building
        // every built-in took 16-18 s, holding its thread. Unless `lazy` is
        // given, WebGL2 starts lazy and builds only what is drawn (or what
        // `compileAsync` finds in the scene); WebGPU builds without blocking,
        // so stays eager.
        // A build that records WebGL2's GLSL (web/scripts/record-glsl.mjs)
        // starts eager, so the recording has the built-ins as well as what
        // the page draws.
        const lazyFor = (b) => parameters.lazy ?? (!_optional.glslTakeRecording && (b === 'webgl2' || (b === 'auto' && !globalThis.navigator?.gpu)));
        // older builds have no `newWith`: their constructors by `lazy`
        const make = (c, b) => {
            const lazy = lazyFor(b);
            if (WebRenderer.newWith) return WebRenderer.newWith(c, b, lazy);
            return (lazy ? WebRenderer.newLazy : WebRenderer.new).call(WebRenderer, c);
        };
        if (_panic) throw _panicError();
        let w;
        let used = backend;
        try {
            if (backend === 'webgl2') await _glslReady();
            w = await _untilPanic(make(canvas, backend));
        } catch (e) {
            const fresh = backend === 'auto' && parameters.fallback !== false && WebRenderer.newWith ? _replaceCanvas(canvas) : null;
            if (!fresh) throw e;
            console.warn('[threers] WebGPU failed, falling back to WebGL2:', e?.message ?? e);
            canvas = fresh;
            used = 'webgl2';
            await _glslReady();
            w = await _untilPanic(make(canvas, 'webgl2'));
        }
        const r = Object.create(WebGLRenderer.prototype);
        r._w = w;
        r._canvas = canvas;
        _liveRenderers.add(w);
        if (parameters.uploadBudget != null) w.setUploadBudget?.(parameters.uploadBudget);
        // three.js `shadowMap`; autoUpdate / needsUpdate live in wasm (a
        // render with autoUpdate off redraws the maps only when needsUpdate is
        // set, and clears it).
        let shadowType = 1;
        w.setShadowType?.(shadowType);
        r.shadowMap = {
            enabled: true,
            // three.js's filter: Basic, PCF (the default), PCFSoft, and VSM —
            // drawn as percentage-closer soft shadows (see `setShadowType`).
            get type() { return shadowType; },
            set type(v) { shadowType = Number(v) || 0; w.setShadowType?.(shadowType); },
            get autoUpdate() { return w.shadowMapAutoUpdate ?? true; },
            set autoUpdate(v) { if ('shadowMapAutoUpdate' in w) w.shadowMapAutoUpdate = !!v; },
            get needsUpdate() { return w.shadowMapNeedsUpdate ?? false; },
            set needsUpdate(v) { if ('shadowMapNeedsUpdate' in w) w.shadowMapNeedsUpdate = !!v; },
        };
        // three.js clipping: the renderer's planes clip everything, a
        // material's only with localClippingEnabled (see _syncClipPlane).
        r.localClippingEnabled = false;
        r.clippingPlanes = [];
        // Push toneMapping / exposure into wasm — assigning the JS fields alone
        // left the GPU on NoToneMapping, so sunlit Earth clipped to flat white.
        r._toneMapping = 0;
        r._toneMappingExposure = 1;
        Object.defineProperty(r, 'toneMapping', {
            get() { return r._toneMapping; },
            set(v) {
                r._toneMapping = Number(v) || 0;
                r._w.setToneMapping?.(r._toneMapping, r._toneMappingExposure);
            },
            configurable: true, enumerable: true,
        });
        Object.defineProperty(r, 'toneMappingExposure', {
            get() { return r._toneMappingExposure; },
            set(v) {
                r._toneMappingExposure = Number(v);
                r._w.setToneMapping?.(r._toneMapping, r._toneMappingExposure);
            },
            configurable: true, enumerable: true,
        });
        // three.js `antialias`: 4× MSAA on the forward pass, off by default.
        r._antialias = parameters.antialias === true;
        r._w.setMsaa?.(r._antialias ? 4 : 1);
        // three.js `trackTimestamp`: GPU time in `info.render.gpuMs`, off by
        // default. Each renderer timing itself holds timestamp query sets, of
        // which Metal gives a device only about 32.
        r._w.setGpuTiming?.(parameters.trackTimestamp === true);
        // threers extras, both off as three.js renders: geometric specular
        // antialiasing in place of `geometryRoughness`, and a transparent
        // Standard/Physical surface's alpha raised by its reflectance.
        r._specularAntialiasing = false;
        r._reflectiveTransparency = false;
        Object.defineProperty(r, 'specularAntialiasing', {
            get() { return r._specularAntialiasing; },
            set(v) { r._specularAntialiasing = !!v; r._w.setSpecularAntialiasing?.(r._specularAntialiasing); },
            configurable: true, enumerable: true,
        });
        Object.defineProperty(r, 'reflectiveTransparency', {
            get() { return r._reflectiveTransparency; },
            set(v) { r._reflectiveTransparency = !!v; r._w.setReflectiveTransparency?.(r._reflectiveTransparency); },
            configurable: true, enumerable: true,
        });
        // three.js sizing state: `_width`/`_height` are logical (CSS) pixels,
        // the canvas holds `floor(size × pixelRatio)` device pixels. Like
        // three.js, the starting size is whatever the canvas already has.
        r._pixelRatio = 1;
        // threers: `setAnimationLoop` skips a display frame while the GPU is
        // this many frames behind (0: never)
        r.maxFramesAhead = 2;
        r._width = canvas.width;
        r._height = canvas.height;
        r._viewport = new Vector4(0, 0, r._width, r._height);
        r._scissor = new Vector4(0, 0, r._width, r._height);
        r._scissorTest = false;
        // three.js's default clear colour (black, opaque). It only becomes the
        // background of a `scene.background = null` render once set
        // explicitly — until then such scenes keep threers' own default, so
        // pages that never call setClearColor look exactly as before.
        r._clearColor = new Color(0x000000);
        r._clearAlpha = 1;
        r._clearColorSet = false;
        r.xr = new WebXRManager(r);
        return r;
    }
    get domElement() { return this._canvas; }
    /// threers: the backend this renderer got, `'webgpu'` or `'gl'` (WebGL2).
    /// On `'gl'` there is no compute, so bloom, ambient occlusion and the
    /// packed post chain switch themselves off.
    get backend() { return this._w.backend?.() ?? 'unknown'; }
    /// threers: whether the device runs compute passes (false on WebGL2).
    get supportsCompute() { return this._w.supportsCompute?.() ?? false; }
    /// threers: MSAA samples on the canvas pass, 1 (off) or 4. Set any count
    /// above 1 for 4×; `antialias: true` at `create` sets 4.
    get msaa() { return this._w.msaa?.() ?? (this._antialias ? 4 : 1); }
    set msaa(samples) { this._w.setMsaa?.(Number(samples) || 1); }
    /// threers: one antialiasing setting for the canvas — `'off'`, `'fast'`
    /// (4× MSAA) or `'high'` (4× MSAA and temporal AA). three.js has only the
    /// `antialias` flag at construction; this can change at any time.
    get antialiasLevel() { return this._antialiasLevel ?? (this._antialias ? 'fast' : 'off'); }
    set antialiasLevel(level) {
        if (this._w.setAntialias?.(String(level))) this._antialiasLevel = String(level);
        else console.warn(`antialiasLevel: '${level}' is not 'off', 'fast' or 'high'`);
    }
    /// threers: bytes of new geometry one render uploads, or null (the
    /// default) for no limit. A mesh drawn for the first time past it is left
    /// out of that frame and uploaded by a later one, so a burst of new meshes
    /// spreads over frames instead of stalling one; the first new mesh of a
    /// render always goes. `deferredUploads` says how many the last render
    /// left out: keep rendering while it is above zero.
    get uploadBudget() { return this._w.uploadBudget ?? null; }
    set uploadBudget(bytes) {
        this._w.setUploadBudget?.(shimUploadBudget(bytes == null ? undefined : Number(bytes)));
    }
    get deferredUploads() { return this._w.deferredUploads ?? 0; }
    /// threers: bytes of buffers from replaced or disposed geometry kept for
    /// reuse by the next upload of about their size (default 64 MiB). 0 frees
    /// them outright. The pool is the device's, shared by its renderers
    /// while `shareGeometry` is on.
    get bufferPoolBytes() { return shimBufferPoolBytes(this._bufferPoolBytes); }
    set bufferPoolBytes(bytes) {
        this._bufferPoolBytes = shimBufferPoolBytes(Number(bytes));
        this._w.setBufferPoolBytes?.(this._bufferPoolBytes);
    }
    /// threers: share geometry uploads (buffers, uv sets, morph targets,
    /// skinning, the buffer pool) with the other renderers on this device, so
    /// each geometry is uploaded once for all of them (default true).
    get shareGeometry() { return this._w.shareGeometry ?? true; }
    set shareGeometry(on) { this._w.setShareGeometry?.(Boolean(on)); }
    /// three.js `info`, as far as threers counts: what is on the GPU now.
    get info() {
        return {
            memory: {
                geometries: this._w.cachedGeometryCount?.() ?? 0,
                // threers: GPU bytes of those geometries' vertex and index buffers
                geometryBytes: this._w.cachedGeometryBytes?.() ?? 0,
                textures: this._w.cachedTextureCount?.() ?? 0,
                // threers: replaced geometry's buffers kept for reuse, and uploads they served
                bufferPool: (([bytes, reused]) => ({ bytes, reused }))(this._w.bufferPoolStats?.() ?? [0, 0]),
            },
            render: {
                frame: this._frame ?? 0,
                // threers: GPU ms of the main pass and the shadow passes, on the
                // GPU's clock, a few frames old; null without `trackTimestamp`,
                // without timestamp queries (WebGL2) or before the first lands
                ...(([gpuMs, shadowGpuMs]) => ({ gpuMs: gpuMs || null, shadowGpuMs: shadowGpuMs || null }))(this._w.gpuTimings?.() ?? [0, 0]),
            },
            programs: null,
            autoReset: true,
            reset() {},
        };
    }
    /// three.js `compile(scene, camera)`: build the pipelines the scene's
    /// materials need, custom shaders included, and upload its geometry and
    /// textures, so the first frame that draws them does not stall. threers
    /// does it by drawing the scene once off screen (culling off, the upload
    /// budget lifted); nothing reaches the canvas. Returns the materials, as
    /// three.js's does.
    compile(scene, camera) {
        const materials = new Set();
        if (!scene?.isScene || !camera?._w) return materials;
        this._prepareRender(scene, camera);
        scene.traverse?.((o) => {
            for (const m of [].concat(o.material ?? [])) materials.add(m); // glue: marshal
        });
        if (this._w.compile) this._w.compile(scene._w, camera._w);
        return materials;
    }
    /// three.js `compileAsync(scene, camera)`: `compile`, and on a lazy WebGPU
    /// renderer the built-in pipelines too, with validation's verdict awaited
    /// (a browser cannot block on it). On WebGL2 only what the scene draws
    /// (`compile`): there every built-in is a synchronous shader compile, and
    /// all of them took Safari 16 s. With WebGL2's GLSL recorded (`GLSL=1`),
    /// an eager renderer's built-ins are compiled by the browser in parallel
    /// from `create` on, and this waits for them without holding the page.
    async compileAsync(scene, camera) {
        if (_panic) throw _panicError();
        if (this.backend !== 'gl') {
            const warm = this._w.warmUp?.();
            if (warm?.run) await _untilPanic(warm.run());
        }
        // With WebGL2's GLSL recorded, the programs made so far (an eager
        // renderer's built-ins) only started the browser compiling, in
        // parallel: wait for them between frames, not in the draw below.
        if (this.backend === 'gl' && _glsl.stages > 0 && this._w.glslPendingCompiles) {
            await _untilPanic(_glslCompiled(this._w));
        }
        if (_panic) throw _panicError();
        const materials = this.compile(scene, camera);
        await new Promise((r) => setTimeout(r, 0));
        return materials;
    }
    /// three.js `dispose()`: stop the animation loop and free the renderer.
    /// The canvas keeps its context; make a new renderer on a new canvas.
    dispose() {
        this.setAnimationLoop(null);
        _liveRenderers.delete(this._w);
        try { this._w.free?.(); } catch { /* already freed */ }
        this._w = null;
    }
    /// three.js `setAnimationLoop(callback)`: `callback(time, frame)` every
    /// display frame, or every headset frame while an XR session runs (the
    /// window's frames stop then). `null` stops it. A display frame is
    /// skipped while the GPU is `maxFramesAhead` frames behind (for up to
    /// 250 ms): Firefox otherwise queues frames without limit when the GPU
    /// falls behind, and on a Retina Mac the picture trailed the input by
    /// seconds.
    setAnimationLoop(callback) {
        this._loop = callback;
        if (this.xr._x) { this.xr._x.setAnimationLoop(this.xr._frame(callback)); return; }
        if (this._raf) cancelAnimationFrame(this._raf);
        this._raf = null;
        let ranAt = -Infinity;
        const tick = (t) => {
            this._raf = requestAnimationFrame(tick);
            const ahead = this.maxFramesAhead;
            if (shimSkipFrame(t, ranAt, ahead, this._w?.framesInFlight?.() ?? 0)) return;
            ranAt = t;
            this._loop?.(t);
        };
        if (callback) this._raf = requestAnimationFrame(tick);
    }
    /// three.js `setSize`: `width`/`height` are CSS pixels; the drawing buffer
    /// becomes `floor(size × pixelRatio)`. `updateStyle` (default true) also
    /// sets the canvas's CSS size. Resets the viewport to the whole canvas.
    setSize(w, h, updateStyle = true) {
        this._width = w;
        this._height = h;
        [this._canvas.width, this._canvas.height] = shimDrawingBufferSize(w, h, this._pixelRatio);
        if (updateStyle !== false && this._canvas.style) {
            this._canvas.style.width = `${w}px`;
            this._canvas.style.height = `${h}px`;
        }
        this._w.setSize(this._canvas.width, this._canvas.height);
        this._resetViewport(w, h);
    }
    getSize(target = new Vector2()) { return target.set(this._width, this._height); }
    getPixelRatio() { return this._pixelRatio; }
    /// three.js `setPixelRatio`: re-sizes the drawing buffer to keep the CSS
    /// size, and scales viewport/scissor rectangles from here on. Pages that
    /// size the canvas in device pixels themselves never call this and keep
    /// a ratio of 1.
    setPixelRatio(value) {
        if (value === undefined || !Number.isFinite(Number(value)) || Number(value) <= 0) return;
        this._pixelRatio = Number(value);
        this._w.setPixelRatio?.(this._pixelRatio);
        this.setSize(this._width, this._height, false);
    }
    getDrawingBufferSize(target = new Vector2()) {
        return target.fromArray(shimDrawingBufferSize(this._width, this._height, this._pixelRatio));
    }
    setDrawingBufferSize(width, height, pixelRatio) {
        this._width = width;
        this._height = height;
        this._pixelRatio = pixelRatio;
        this._w.setPixelRatio?.(pixelRatio);
        [this._canvas.width, this._canvas.height] = shimDrawingBufferSize(width, height, pixelRatio);
        this._w.setSize(this._canvas.width, this._canvas.height);
        this._resetViewport(width, height);
    }
    /// Viewport back to the whole canvas. `resetViewport` rather than
    /// `setViewport(0, 0, w, h)`: an explicit viewport is what tells the WebGL2
    /// backend a page composes frames from several draws, and a resize is not that.
    _resetViewport(w, h) {
        this._viewport.set(0, 0, w, h);
        if (this._w.resetViewport) this._w.resetViewport();
        else this._w.setViewport?.(0, 0, w, h);
    }
    /// three.js `setViewport` / `setScissor` (bottom-left origin, CSS pixels,
    /// accepts a Vector4 too) and `setScissorTest`. Rendering several views
    /// into one canvas per frame works as in three.js:
    ///
    ///     renderer.autoClear = false; renderer.setScissorTest(true);
    ///     for each view: setViewport; setScissor; setClearColor; clear(); render
    setViewport(x, y, width, height) {
        if (x && typeof x === 'object') ({ x, y, z: width, w: height } = x);
        this._viewport.set(x, y, width, height);
        this._w.setViewport?.(x, y, width, height);
    }
    getViewport(target = new Vector4()) { return target.copy(this._viewport); }
    setScissor(x, y, width, height) {
        if (x && typeof x === 'object') ({ x, y, z: width, w: height } = x);
        this._scissor.set(x, y, width, height);
        this._w.setScissor?.(x, y, width, height);
    }
    getScissor(target = new Vector4()) { return target.copy(this._scissor); }
    setScissorTest(enabled) { this._scissorTest = !!enabled; this._w.setScissorTest?.(!!enabled); }
    getScissorTest() { return this._scissorTest; }
    get autoClear() { return this._autoClear ?? true; }
    set autoClear(v) { this._autoClear = !!v; this._w.setAutoClear?.(!!v); }
    /// three.js `setClearColor(color, alpha = 1)`: what `clear()` fills with,
    /// and the background of renders whose `scene.background` is null.
    setClearColor(color, alpha = 1) {
        const hex = _clearColorHex(color);
        if (hex == null) return;
        this._clearColor = new Color(hex);
        this._clearAlpha = shimClearAlpha(Number(alpha));
        this._clearColorSet = true;
    }
    getClearColor(target = new Color()) { return target.setHex(this._clearColor.getHex()); }
    getClearAlpha() { return this._clearAlpha; }
    setClearAlpha(alpha) {
        this._clearAlpha = Number(alpha);
        this._clearColorSet = true;
    }
    /// three.js `clear(color, depth, stencil)`. Colour fills with the clear
    /// colour — only inside the scissor while the scissor test is on — on the
    /// canvas or the active render target. Depth needs no work here: every
    /// render clears depth itself; there is no stencil.
    clear(color = true, _depth = true, _stencil = true) {
        if (color) this._w.clear?.(_color(this._clearColor.getHex()), this._clearAlpha);
    }
    clearColor() { this.clear(true, false, false); }
    clearDepth() {}
    clearStencil() {}
    /// Point a null-background scene at the clear colour once one was set, and
    /// back at threers' default otherwise (the scene may be shared with a
    /// renderer that never set one).
    _syncClearBackground(scene) {
        if (!scene?._w || scene._background != null) return;
        const bg = shimClearBackground(!!this._clearColorSet, this._clearColor.getHex(), this._clearAlpha,
            !!scene._bgFromClearColor, scene._backgroundAlpha);
        if (!bg.length) return;
        scene._w.background = _color(bg[0]);
        scene._w.setBackgroundAlpha?.(bg[1]);
        scene._bgFromClearColor = bg[2] === 1;
    }
    setRenderTarget(target) {
        if (target === null || target === undefined) {
            this._w.setRenderTarget(0);
            this._currentRenderTarget = null;
            return;
        }
        if (!target._w) {
            // Lazy-allocate the wgpu render target now that we have the renderer.
            target._w = (target._halfFloat || target.type === HalfFloatType) && WebRenderTarget.newHalfFloat
                ? WebRenderTarget.newHalfFloat(this._w, target.width, target.height)
                : new WebRenderTarget(this._w, target.width, target.height);
        }
        // Make sure target.texture._w is a Texture handle backed by the RT view.
        if (target.texture && !target.texture._w_isExternal) {
            const tex_w = this._w.renderTargetTexture(target._w);
            target.texture._w = tex_w;
            target.texture._w_isExternal = true;
        }
        _syncTargetColorSpace(target);
        this._w.setRenderTarget(target._w.id);
        this._currentRenderTarget = target;
    }
    getRenderTarget() { return this._currentRenderTarget || null; }
    /// Apply one of the built-in post-fx passes: read from `inputRT`, write to
    /// the canvas surface. `effectKind`: 0=copy/passthrough, 1=fxaa, 2=film,
    /// 3=dotscreen, 4=halftone, 5=glitch. `time` is seconds (for time-tied
    /// effects); `p2` is a `[x, y, z, w]` array of per-effect tuning values.
    /// For SSAO (kind 11), pass `depthRT`, `normalRT`, and `cam` from
    /// `_postFxCameraFrom()`.
    applyPostFx(inputRT, effectKind, time = 0, p2 = new Float64Array(4), additive = false, depthRT = null, normalRT = null, cam = null, p3 = new Float64Array(4)) {
        if (!inputRT?._w) return;
        const depthId = depthRT?._w?.id ?? 0;
        const normalId = normalRT?._w?.id ?? 0;
        const c = cam || _defaultPostFxCam();
        this._w.applyPostFx(
            inputRT._w.id, depthId, normalId, effectKind, time,
            p2[0], p2[1], p2[2], p2[3],
            p3[0], p3[1], p3[2], p3[3],
            additive ? 1 : 0,
            c.near, c.far, c.kernelRadius, c.kernelSize, c.proj, c.invProj,
        );
    }
    applyPostFxToRT(inputRT, outputRT, effectKind, time = 0, p2 = new Float64Array(4), depthRT = null, normalRT = null, cam = null, p3 = new Float64Array(4)) {
        if (!inputRT?._w) return;
        if (!outputRT._w) {
            outputRT._w = (outputRT._halfFloat || outputRT.type === HalfFloatType) && WebRenderTarget.newHalfFloat
                ? WebRenderTarget.newHalfFloat(this._w, outputRT.width, outputRT.height)
                : new WebRenderTarget(this._w, outputRT.width, outputRT.height);
        }
        if (outputRT.texture && !outputRT.texture._w_isExternal) {
            const tex_w = this._w.renderTargetTexture(outputRT._w);
            outputRT.texture._w = tex_w;
            outputRT.texture._w_isExternal = true;
        }
        const depthId = depthRT?._w?.id ?? 0;
        const normalId = normalRT?._w?.id ?? 0;
        const c = cam || _defaultPostFxCam();
        this._w.applyPostFxToRT(
            inputRT._w.id, outputRT._w.id, depthId, normalId, effectKind, time,
            p2[0], p2[1], p2[2], p2[3],
            p3[0], p3[1], p3[2], p3[3],
            c.near, c.far, c.kernelRadius, c.kernelSize, c.proj, c.invProj,
        );
    }
    async readRenderTargetPixels(target, x, y, width, height, buffer) {
        if (!target?._w) return;
        // three.js reads a `HalfFloatType` target into a `Uint16Array` of half
        // floats, and an 8-bit one as its colour space says: linear for the
        // default `NoColorSpace`, encoded for `SRGBColorSpace`.
        if (target._halfFloat) {
            const raw = await this._w.readRenderTargetF16(target._w.id, x, y, width, height);
            const halves = raw && new Uint16Array(raw.buffer, raw.byteOffset, raw.byteLength >> 1);
            if (buffer && halves) buffer.set(halves);
            return halves;
        }
        _syncTargetColorSpace(target);
        const bytes = await this._w.readRenderTargetPixels(target._w.id, x, y, width, height);
        if (buffer && bytes) buffer.set(bytes);
        return bytes;
    }
    async readRenderTargetF16(target, x = 0, y = 0, w, h) {
        if (!target?._w || !this._w?.readRenderTargetF16) return null;
        const width = w ?? target.width ?? this._canvas?.width ?? 800;
        const height = h ?? target.height ?? this._canvas?.height ?? 600;
        return this._w.readRenderTargetF16(target._w.id, x, y, width, height);
    }
    render(scene, camera) {
        if (this.xr.isPresenting && !this._currentRenderTarget && scene?._w && camera?.isPerspectiveCamera) {
            this.xr._render(scene, camera);
            return;
        }
        if (scene && !scene.isScene && scene instanceof Object3D) {
            this._renderRoot(scene, camera);
            return;
        }
        this._prepareRender(scene, camera);
        this._stepFur(scene._w, camera);
        if (this._captions?._w && this._w.renderWithCaptions) {
            this._w.renderWithCaptions(scene._w, camera._w, this._captions._w, this.captionTime ?? 0);
        } else {
            this._w.render(scene._w, camera._w);
        }
        _lodReadBack(scene._graph);
        this._frame = shimNextFrame(this._frame);
    }
    /// threers extension: draw `overlay`'s cue (a `CaptionOverlay`) over every
    /// frame from now on, at `renderer.captionTime` seconds; null stops.
    setCaptions(overlay) { this._captions = overlay ?? null; return this; }
    getCaptions() { return this._captions ?? null; }
    /// threers: advance a scene's fur (wind, flutter, inertia) on this
    /// renderer's clock — the frame step clamped so a paused tab does not
    /// fling it.
    _stepFur(w, camera) {
        if (!w?.stepFur) return;
        const nowMs = globalThis.performance?.now?.() ?? Date.now();
        const [start, now, elapsed, dt] = shimFurStep(nowMs, this._furStart, this._furLast);
        this._furStart = start;
        this._furLast = now;
        w.stepFur(elapsed, dt);
        // Particles, snow and sand, on the same clock; alpha-blended
        // particles sorted from the camera.
        // Candles flicker on the same clock.
        w.stepCandles?.(elapsed);
        if (w.stepParticles) {
            _linkParticles();
            const e = camera?.matrixWorld?.elements;
            w.stepParticles(dt, e ? e[12] : 0, e ? e[13] : 0, e ? e[14] : 0);
        }
    }
    /// three.js draws any Object3D as the root (`renderer.render(gltf.scene,
    /// camera)` with the `Group` a GLTFLoader gives). An object outside every
    /// Scene is mirrored into the hidden graph, so that is what is drawn — with
    /// only this object's tree under its root for the draw, on the background
    /// a Scene without one gets. (An object inside a Scene draws that Scene.)
    _renderRoot(root, camera) {
        this._prepareRender(root, camera);
        const top = _mirrorRoot(root);
        if (top.isScene) {
            this._stepFur(top._w, camera);
            this._w.render(top._w, camera._w);
            _lodReadBack(top._graph);
            return;
        }
        top._syncNow();
        const graph = _hiddenGraph();
        const w = graph.w;
        this._stepFur(w, camera);
        w.background = _color(this._clearColorSet ? this._clearColor.getHex() : _DEFAULT_SCENE_BACKGROUND);
        w.setBackgroundAlpha?.(this._clearColorSet ? this._clearAlpha : 1);
        const others = Array.from(graph.detachedIds);
        w.setChildren(graph.root, new Float64Array([top._m.id]));
        try {
            this._w.render(w, camera._w);
        } finally {
            w.setChildren(graph.root, new Float64Array(others));
        }
        _lodReadBack(graph);
    }
    /// Everything `render` does before the draw: three.js's world-matrix
    /// update (which syncs the scene's wasm graph), material hooks,
    /// onBeforeRender, the camera pose and the clear-colour background.
    /// Shared with `QuadView.render`, which draws the same scene several times.
    _prepareRender(scene, camera) {
        // Fire material.onBeforeCompile once per material on first render, and
        // give materials a chance to re-upload mutated uniforms (e.g. Sky).
        const hooks = [];
        const clipped = [];
        const globalClip = this.clippingPlanes?.length > 0;
        // This render's identity: a material shared by many meshes syncs once.
        const pass = {};
        scene._syncColors?.();
        scene._syncEnvironmentRotation?.();
        scene.traverse?.((o) => {
            const mats = [].concat(o.material ?? []);
            for (const m of mats) _syncMaterialForRender(m, pass); // glue: marshal
            if (o.onBeforeRender && o.onBeforeRender !== Object3D.prototype.onBeforeRender) hooks.push(o);
            // anything with a plane now, or one sent before that may need clearing
            if (mats.length && (o._m?.clip || globalClip || (this.localClippingEnabled && mats[0].clippingPlanes?.length))) clipped.push(o);
        });
        // Per-object onBeforeRender hooks (Reflector / Refractor / Water etc).
        // Guarded against recursion: each hook can render to its own RT but
        // sets _inRender to prevent infinite re-entry through this same path.
        if (!this._inRender && hooks.length) {
            this._inRender = true;
            camera?.updateWorldMatrix?.(true, false);
            for (const o of hooks) o.onBeforeRender(this, scene, camera); // glue: marshal
            this._inRender = false;
        }
        // three.js: `scene.updateMatrixWorld()` and `camera.updateMatrixWorld()`;
        // the scene's also brings its wasm graph up to date.
        if (scene.matrixWorldAutoUpdate !== false) scene.updateMatrixWorld?.();
        else scene._syncNow?.();
        // after the sync, so objects added this frame have their nodes
        for (const o of clipped) _syncClipPlane(this, o); // glue: marshal
        // Orbit/trackball controls own the wasm camera pose — don't push stale
        // JS over it; only their zoom (a camera without one has none to push).
        if (camera?._orbitControlled) camera._w?.setZoom?.(camera.zoom ?? 1);
        else camera?._sync?.();
        this._syncClearBackground(scene);
    }
}
/// A material's per-frame sync before a render: colours and textures,
/// `onBeforeCompile` on its first, and `updateUniforms` (Sky and such). Once
/// per `pass` (one render's token): the scene's other users of `m` skip it.
function _syncMaterialForRender(m, pass) {
    if (m._syncedIn === pass) return;
    m._syncedIn = pass;
    _syncMaterialColors(m);
    _syncMaterialTextures(m);
    m._syncVolumes?.();
    m._syncTextures?.();
    m._syncUniforms?.();
    m._runOnBeforeCompile?.();
    if (m.updateUniforms) {
        m.updateUniforms();
        _materialChanged(m);
    }
}
export const WebGPURenderer = WebGLRenderer;

// ---- Captions (threers extension, `captions` feature) ----
/// The wasm caption classes, or a clear error in a build without them.
function _captionsWasm() {
    const T = _optional.WebCaptionTrack, O = _optional.WebCaptionOverlay;
    if (!T || !O) throw new Error('threers: captions are not in this build. Rebuild with the `captions` Cargo feature (VARIANT=full has it; mini does not).');
    return { T, O };
}
/// `[r, g, b, a]` bytes from '#rgb', '#rrggbb', '#rrggbbaa', 0xRRGGBB or a Color.
function _rgba8(c, alpha = 255) {
    if (Array.isArray(c)) return [c[0] | 0, c[1] | 0, c[2] | 0, c[3] ?? alpha];
    if (typeof c === 'string' && c.startsWith('#')) return shimRgba8Css(c, alpha);
    return shimRgba8Hex(_clearColorHex(c) ?? 0xffffff, alpha);
}

/// threers extension (not in three.js): a timed-text track, WebVTT or SRT,
/// as `crate::captions::CaptionTrack`. Draw it with a `CaptionOverlay` and
/// `renderer.setCaptions(overlay)`.
export class CaptionTrack {
    constructor(w) { this._w = w ?? new (_captionsWasm().T)(); }
    /// WebVTT or SRT, told apart by the text.
    static parse(text) { return new CaptionTrack(_captionsWasm().T.parse(text)); }
    static parseSrt(text) { return new CaptionTrack(_captionsWasm().T.parseSrt(text)); }
    static parseVtt(text) { return new CaptionTrack(_captionsWasm().T.parseVtt(text)); }
    addCue(start, end, text) { this._w.addCue(start, end, text); return this; }
    setLanguage(language) { this._w.setLanguage(language); return this; }
    setLabel(label) { this._w.setLabel(label); return this; }
    shift(seconds) { this._w.shift(seconds); return this; }
    get length() { return this._w.length(); }
    /// Seconds to the end of the last cue.
    get duration() { return this._w.duration(); }
    /// The text showing at `time` seconds ('' between cues).
    textAt(time) { return this._w.textAt(time); }
    toSrt() { return this._w.toSrt(); }
    toVtt() { return this._w.toVtt(); }
    /// An object URL of this track as WebVTT, for a `<track src>`. Revoke it when done.
    toTrackUrl() { return URL.createObjectURL(new Blob([this.toVtt()], { type: 'text/vtt' })); }
    dispose() { this._w?.free?.(); this._w = null; }
}

/// threers extension: draws a `CaptionTrack`'s current cue over the frame, on
/// the GPU, before it is presented: no second canvas, no DOM text to sync.
/// `style` is as `setStyle`'s.
export class CaptionOverlay {
    constructor(track, style = {}) {
        this.track = track;
        this._w = new (_captionsWasm().O)(track._w);
        this.setStyle(style);
    }
    setTrack(track) { this.track = track; this._w.setTrack(track._w); return this; }
    /// Scale the style with the canvas height (it is authored for 1080p).
    setAutoScale(on) { this._w.setAutoScale(!!on); return this; }
    /// A TrueType font, as bytes.
    setFont(ttf) { this._w.setFont(ttf instanceof Uint8Array ? ttf : new Uint8Array(ttf)); return this; }
    /// The frame size the overlay is laid out for (the renderer sets it to the canvas's).
    setSize(width, height) { this._w.setSize(width, height); return this; }
    /// Rasterise for `time` seconds if the cue changed; whether it did.
    update(time) { return this._w.update(time); }
    /// Whether a cue is showing after the last `update`.
    get visible() { return this._w.isVisible(); }
    /// The overlay's RGBA8 pixels, transparent where there is no caption.
    rgba() { return this._w.rgba(); }
    /// Any of: `fontSize` (px), `color`, `outlineColor` and `outlineWidth`,
    /// `background`, `shadowColor` and `shadowOffset` ([dx, dy]), `margin`,
    /// `padding`, `lineHeight` (× the size), `maxWidth` (fraction of the
    /// width), `align` ('left' | 'center' | 'right'), `anchor` ('top' |
    /// 'middle' | 'bottom'). Colours are CSS hex ('#rrggbbaa' for alpha),
    /// numbers or `Color`s.
    setStyle(style = {}) {
        const w = this._w, st = this._style = { ...(this._style ?? {}), ...style };
        if (style.fontSize !== undefined) w.setFontSize(Number(style.fontSize));
        if (style.color !== undefined) w.setColor(..._rgba8(style.color));
        if (style.outlineColor !== undefined || style.outlineWidth !== undefined) {
            w.setOutline(..._rgba8(st.outlineColor ?? '#000000'), Number(st.outlineWidth ?? 2));
        }
        if (style.background !== undefined) w.setBackground(..._rgba8(style.background));
        if (style.shadowColor !== undefined || style.shadowOffset !== undefined) {
            const [dx, dy] = st.shadowOffset ?? [2, 2];
            w.setShadow(..._rgba8(st.shadowColor ?? '#000000'), dx, dy);
        }
        if (style.margin !== undefined) w.setMargin(Number(style.margin));
        if (style.padding !== undefined) w.setPadding(Number(style.padding));
        if (style.lineHeight !== undefined) w.setLineHeight(Number(style.lineHeight));
        if (style.maxWidth !== undefined) w.setMaxWidth(Number(style.maxWidth));
        if (style.align !== undefined) w.setAlign(String(style.align));
        if (style.anchor !== undefined) w.setAnchor(String(style.anchor));
        return this;
    }
    dispose() { this._w?.free?.(); this._w = null; }
}

// A render target's `texture.colorSpace`, to the wasm target that decides
// what its read-back returns, and its `samples`, to the one that decides
// whether it is drawn multisampled.
function _syncTargetColorSpace(target) {
    target?._w?.setSrgbColorSpace?.(target.texture?.colorSpace === 'srgb');
    target?._w?.setSamples?.(target.samples | 0);
}

/// threers extension (not in three.js): a CAD-style quad viewport — top,
/// front and side orthographic panes (Y-up, third-angle) plus your
/// perspective camera, on one canvas. Pane names are `'top' | 'front' |
/// 'side' | 'perspective'`; rectangles are three.js's (bottom-left origin,
/// CSS pixels), so flip a DOM mouse y (`height - y`) before `paneAt`.
///
///     const quad = new QuadView();
///     quad.frameScene(scene);
///     function frame() { quad.render(renderer, scene, camera); }
export class QuadView {
    constructor() {
        const C = _optional.WebQuadView;
        if (!C) throw new Error('QuadView: this wasm build has no WebQuadView binding');
        this._w = new C();
    }
    /// Panes in grid order: top-left, top-right, bottom-left, bottom-right.
    get layout() { return this._w.layout(); }
    set layout(panes) { this._w.setLayout(panes[0], panes[1], panes[2], panes[3]); }
    get gap() { return this._w.gap; }
    set gap(v) { this._w.gap = v; }
    get border() { return this._w.border; }
    set border(v) { this._w.border = v; }
    get margin() { return this._w.margin; }
    set margin(v) { this._w.margin = v; }
    /// Colour of the gap and border; null leaves them untouched.
    set gapColor(c) {
        if (c == null) this._w.clearGapColor();
        else this._w.setGapColor(_color(_clearColorHex(c)));
    }
    /// Background for one pane, overriding `scene.background`; null removes it.
    setPaneBackground(pane, color) {
        if (color == null) this._w.clearPaneBackground(pane);
        else this._w.setPaneBackground(pane, _color(_clearColorHex(color)));
        return this;
    }
    /// The pane shown full-size, or null for all four.
    get maximized() { return this._w.maximized() ?? null; }
    set maximized(pane) { this._w.setMaximized(pane ?? undefined); }
    toggleMaximize(pane) { this._w.toggleMaximize(pane); return this; }
    /// Aim the orthographic cameras at a `Box3`.
    frameBox(box) {
        const b = box?._w ?? new WebBox3(
            new WebVector3(box.min.x, box.min.y, box.min.z),
            new WebVector3(box.max.x, box.max.y, box.max.z));
        this._w.frameBox(b);
        return this;
    }
    /// Frame every visible mesh; false when there is nothing to frame.
    frameScene(scene) {
        scene._syncTransforms?.();
        return this._w.frameScene(scene._w);
    }
    /// The framed box's centre — a natural `OrbitControls.target`.
    get target() { const t = this._w.target(); return new Vector3(t[0], t[1], t[2]); }
    /// `pane`'s rectangle as a `Vector4(x, y, width, height)` on a
    /// `width`×`height` canvas (CSS pixels; defaults to `renderer.getSize()`
    /// when a renderer is passed instead), or null when hidden.
    paneRect(pane, width, height) {
        if (width && typeof width === 'object') ({ x: width, y: height } = width.getSize(new Vector2()));
        const r = this._w.paneRect(pane, width, height);
        return r ? new Vector4(r[0], r[1], r[2], r[3]) : null;
    }
    /// The pane under `(x, y)` (bottom-left origin), or null over a gap.
    paneAt(x, y, width, height) {
        if (width && typeof width === 'object') ({ x: width, y: height } = width.getSize(new Vector2()));
        return this._w.paneAt(x, y, width, height) ?? null;
    }
    /// Fit the orthographic frusta to a canvas size (render does this itself).
    fit(width, height) { this._w.fit(width, height); return this; }
    /// The wasm orthographic camera for `'top'`, `'front'` or `'side'`, as
    /// last fitted — a `WebCamera` handle (readPosition / readTarget).
    getOrthoCamera(pane) { return this._w.orthoCamera(pane); }
    /// Draw all visible panes with `renderer` (to the canvas, or its active
    /// render target). `camera` must be a PerspectiveCamera; its aspect is set
    /// per pane on a copy. Renderer viewport/scissor/autoClear are restored.
    render(renderer, scene, camera) {
        this._renderer = renderer;
        this._camera ??= camera;
        renderer._prepareRender(scene, camera);
        this._w.render(renderer._w, scene._w, camera._w);
        _lodReadBack(scene._graph);
    }
    /// Magnification of the orthographic panes (one for all three); framing
    /// resets it to 1.
    get zoom() { return this._w.zoom; }
    set zoom(v) { this._w.zoom = v; }
    /// Move what the orthographic panes are centred on (world units).
    panBy(x, y, z) { this._w.panBy(x, y, z); return this; }
    /// Draw the shadow maps once per render rather than once per pane
    /// (default true; identical pictures).
    get shareShadows() { return this._w.shareShadows; }
    set shareShadows(v) { this._w.shareShadows = !!v; }
    /// Frame every visible mesh in every pane: orthographic panes at zoom 1,
    /// `camera` moved along its line of sight to fit.
    frameAll(scene, camera = this._camera) {
        scene._syncTransforms?.();
        if (!camera) return this.frameScene(scene);
        camera._sync?.();
        const ok = this._w.frameAll(scene._w, camera._w);
        this._readCamera(camera);
        return ok;
    }
    _readCamera(camera) {
        if (!camera?._w?.readPosition) return;
        const p = camera._w.readPosition();
        const t = camera._w.readTarget();
        camera.position.set(p.x, p.y, p.z);
        camera.lookAt?.(t.x, t.y, t.z);
    }
    /// Size the panes are laid out at: the renderer's (as `render` uses),
    /// else the element's CSS size.
    _viewSize(el) {
        const s = this._renderer?.getSize?.(new Vector2());
        return Array.from(shimQuadViewSize(s?.x, s?.y, el?.clientWidth, el?.clientHeight));
    }
    /// Mouse/touch interaction on `domElement`: drag in the perspective pane
    /// orbits `camera` (right/middle drag pans), drag in an orthographic pane
    /// pans all three together, the wheel zooms (one scale for the three
    /// orthographic panes, about the cursor), double-click maximises or
    /// restores a pane. `onChange` (if set) is called after anything moves.
    connect(domElement, camera = this._camera) {
        this.disconnect();
        this._dom = domElement;
        if (camera) this._camera = camera;
        const at = (e) => {
            const rect = domElement.getBoundingClientRect();
            const [w, h] = this._viewSize(domElement);
            const sx = rect.width > 0 ? w / rect.width : 1;
            const sy = rect.height > 0 ? h / rect.height : 1;
            return [(e.clientX - rect.left) * sx, (e.clientY - rect.top) * sy, w, h];
        };
        const changed = () => { this._readCamera(this._camera); this.onChange?.(); };
        const push = () => {
            const cam = this._camera;
            if (cam && !cam._orbitControlled) cam._sync?.();
        };
        const doc = domElement.ownerDocument || (typeof document !== 'undefined' ? document : null);
        let pointerId = null;
        const move = (e) => {
            if (e.pointerId !== pointerId || !this._camera) return;
            const [x, y] = at(e);
            if (this._w.pointerMove(this._camera._w, x, y)) changed();
        };
        const up = (e) => {
            if (pointerId == null || e.pointerId !== pointerId) return;
            try { domElement.releasePointerCapture?.(pointerId); } catch (_) { /* already released */ }
            pointerId = null;
            this._w.pointerUp();
            doc?.removeEventListener('pointermove', move);
            doc?.removeEventListener('pointerup', up);
            doc?.removeEventListener('pointercancel', up);
        };
        const down = (e) => {
            if (!this._camera || pointerId != null) return;
            push();
            const [x, y, w, h] = at(e);
            const pane = this._w.pointerDown(this._camera._w, x, y, e.button, w, h);
            if (pane == null) return;
            e.preventDefault();
            pointerId = e.pointerId;
            domElement.setPointerCapture?.(pointerId);
            doc?.addEventListener('pointermove', move);
            doc?.addEventListener('pointerup', up);
            doc?.addEventListener('pointercancel', up);
        };
        const wheel = (e) => {
            if (!this._camera) return;
            push();
            const [x, y, w, h] = at(e);
            if (this._w.wheel(this._camera._w, x, y, e.deltaY, w, h)) {
                e.preventDefault();
                changed();
            }
        };
        const dbl = (e) => {
            const [x, y, w, h] = at(e);
            if (this._w.dblclick(x, y, w, h) != null) { e.preventDefault(); this.onChange?.(); }
        };
        const menu = (e) => e.preventDefault();
        domElement.addEventListener('pointerdown', down);
        domElement.addEventListener('wheel', wheel, { passive: false });
        domElement.addEventListener('dblclick', dbl);
        domElement.addEventListener('contextmenu', menu);
        if (domElement.style && !domElement.style.touchAction) domElement.style.touchAction = 'none';
        this._listeners = () => {
            up({ pointerId });
            domElement.removeEventListener('pointerdown', down);
            domElement.removeEventListener('wheel', wheel);
            domElement.removeEventListener('dblclick', dbl);
            domElement.removeEventListener('contextmenu', menu);
        };
        return this;
    }
    /// Remove what `connect` added.
    disconnect() {
        this._listeners?.();
        this._listeners = null;
        this._dom = null;
        return this;
    }
}

/**
 * Render frames of `scene` through `renderer` into RGBA buffers.
 *
 * Size defaults to the canvas drawing-buffer size when `width`/`height` omitted.
 * Prefer `frames` or `duration` (seconds × fps) for length.
 * WebM capture sizes snap down to multiples of 8 unless `strictSize: true`.
 *
 * Set `parallel: true` (or `concurrency: N`) to pipeline GPU readbacks across
 * multiple render targets so the next frame can render while a prior map_async
 * completes. Default is sequential (`concurrency: 1`).
 *
 * @returns {Promise<Uint8Array[]>}
 */
export async function captureSceneFrames(renderer, scene, camera, options = {}) {
    const canvas = renderer?.domElement;
    let width = (options.width | 0) || (canvas?.width | 0);
    let height = (options.height | 0) || (canvas?.height | 0);
    const [fps, frameCount] = shimCaptureFrames(options.fps | 0, options.frameCount | 0, options.frames | 0,
        Number(options.duration) || 0);

    const formatInfo = options.format != null
        ? parseVideoFormat(options.format)
        : { format: VideoFormat.Gif, transparent: false };
    const format = formatInfo.format;

    if (format === VideoFormat.Webm && width > 0 && height > 0) {
        const aligned = alignVideoSize(width, height);
        if (aligned.snapped) {
            if (options.strictSize) {
                throw new VideoExportError(
                    `WebM/VP9 requires width and height multiples of 8 (got ${width}×${height})`,
                    VideoExportErrorCode.InvalidDimensions,
                    { hint: `use ${aligned.width}×${aligned.height}` },
                );
            }
            width = aligned.width;
            height = aligned.height;
        }
    }

    if (width <= 0 || height <= 0 || frameCount <= 0) {
        const missing = [];
        if (width <= 0) missing.push('width');
        if (height <= 0) missing.push('height');
        if (frameCount <= 0) missing.push('frames|duration');
        throw new VideoExportError(
            `captureSceneFrames: missing ${missing.join(', ')}`,
            VideoExportErrorCode.InvalidOption,
            { hint: 'pass size()/frames() or ensure the canvas has a drawing buffer' },
        );
    }

    const concurrency = resolveCaptureConcurrency(options, frameCount);
    const signal = options.signal ?? null;
    const onProgress = typeof options.onProgress === 'function' ? options.onProgress : null;
    let mapFrame = typeof options.mapFrame === 'function' ? options.mapFrame : null;
    if (!mapFrame && options.transparentCornerPunch) {
        const punchSize = shimCornerPunchSize(options.transparentCornerPunch === true,
            options.transparentCornerPunch | 0, width, height);
        mapFrame = (rgba) => shimPunchCorner(rgba, width, punchSize);
    }

    const ownedTargets = [];
    /** @type {InstanceType<typeof WebGLRenderTarget>[]} */
    let targets;
    if (Array.isArray(options.renderTargets) && options.renderTargets.length > 0) {
        targets = options.renderTargets.slice(0, concurrency);
        while (targets.length < concurrency) {
            const rt = new WebGLRenderTarget(width, height);
            ownedTargets.push(rt);
            targets.push(rt);
        }
    } else if (options.renderTarget && concurrency === 1) {
        targets = [options.renderTarget];
    } else {
        targets = [];
        for (let i = 0; i < concurrency; i++) {
            const rt = (i === 0 && options.renderTarget)
                ? options.renderTarget
                : new WebGLRenderTarget(width, height);
            if (rt !== options.renderTarget) ownedTargets.push(rt);
            targets.push(rt);
        }
    }

    const prev = renderer.getRenderTarget?.() ?? null;
    /** @type {(Uint8Array|undefined)[]} */
    const frames = new Array(frameCount);
    /** @type {({ index: number, promise: Promise<Uint8Array> }|null)[]} */
    const slots = new Array(concurrency).fill(null);
    const done = new Array(frameCount).fill(false);
    let reported = 0;

    const throwIfAborted = () => {
        if (signal?.aborted) {
            throw new VideoExportError('Video export aborted', VideoExportErrorCode.Aborted, {
                cause: signal.reason,
            });
        }
    };

    const eventTarget = options.eventTarget
        || (options.emitter && typeof options.emitter.dispatchEvent === 'function' ? options.emitter : null);

    const reportThrough = () => {
        while (reported < frameCount && done[reported]) {
            reported += 1;
            const info = {
                phase: 'capture',
                frame: reported,
                frames: frameCount,
                ratio: reported / (frameCount + 1),
                format,
            };
            info.message = formatVideoProgress(info);
            emitProgress(onProgress, info, eventTarget);
        }
    };

    const settleSlot = async (slot) => {
        const job = slots[slot];
        if (!job) return;
        slots[slot] = null;
        const rgba = await job.promise;
        frames[job.index] = rgba;
        done[job.index] = true;
        if (typeof options.onFrame === 'function') options.onFrame(job.index, frameCount);
        reportThrough();
    };

    try {
        if (eventTarget) {
            eventTarget.dispatchEvent(new CustomEvent(VideoExportEvent.Start, {
                detail: { phase: 'capture', frames: frameCount, format, concurrency },
            }));
        }
        for (let i = 0; i < frameCount; i++) {
            throwIfAborted();
            const slot = i % concurrency;
            if (slots[slot]) await settleSlot(slot);

            if (typeof options.update === 'function') options.update(i, frameCount);
            const rt = targets[slot];
            renderer.setRenderTarget(rt);
            renderer.render(scene, camera);

            // Kick off async GPU readback without awaiting — next iterations can
            // render into other targets while this map_async completes.
            const index = i;
            const promise = Promise.resolve(
                renderer.readRenderTargetPixels(rt, 0, 0, width, height),
            ).then((raw) => {
                let rgba = raw instanceof Uint8Array ? raw : new Uint8Array(raw);
                if (mapFrame) rgba = mapFrame(rgba, index, frameCount);
                return rgba;
            });
            slots[slot] = { index, promise };

            if (options.yield !== false) {
                await new Promise((r) => setTimeout(r, 0));
            }
        }

        for (let slot = 0; slot < concurrency; slot++) {
            if (slots[slot]) await settleSlot(slot);
        }
    } catch (err) {
        if (eventTarget) {
            const aborted = VideoExportError.is(err) && err.code === VideoExportErrorCode.Aborted;
            eventTarget.dispatchEvent(new CustomEvent(
                aborted ? VideoExportEvent.Abort : VideoExportEvent.Error,
                { detail: { error: err } },
            ));
        }
        throw err;
    } finally {
        renderer.setRenderTarget(prev);
        for (const rt of ownedTargets) {
            try { rt.dispose?.(); } catch { /* ignore */ }
        }
    }

    return frames;
}

/**
 * threers extension: time smear (`threers::time_smear`). Every moving thing
 * gets echoes of itself at other moments — before it arrives as well as after
 * it has gone; whatever never moves is returned exactly as it was. It needs
 * frames that have not been shown yet, so it works on a captured clip:
 *
 *     const smear = await THREE.TimeSmear.capture(renderer, scene, camera, {
 *         frames: 160, update: (i) => pose(i),
 *     });
 *     smear.set({ strength: 0.35, reach: 0.55 });
 *     ctx.putImageData(smear.imageData(i, 'ghost'), 0, 0);
 *
 * Everything but the capture is Rust (`WebTimeSmear`): `set({ strength,
 * reach, rotation, workWidth, adaptive, dark })`, `params()`, `push(rgba)`,
 * `frame(i, look, gain)` and `imageData(i, look, gain)`, with looks
 * `'faithful'`, `'ghost'`, `'raw'`, `'echo'` and `'source'`.
 */
export class TimeSmear {
    /**
     * Render `frames` frames (calling `update(i, n)` before each) and wrap
     * them. Captures into an sRGB target, so the clip is the picture the
     * screen shows; a plain target would hand back linear light.
     */
    static async capture(renderer, scene, camera, options = {}) {
        const canvas = renderer?.domElement;
        const width = (options.width | 0) || (canvas?.width | 0);
        const height = (options.height | 0) || (canvas?.height | 0);
        const smear = new TimeSmear(width, height);
        const target = options.renderTarget ?? new WebGLRenderTarget(width, height, {
            colorSpace: 'srgb',
            samples: options.samples ?? 4,
        });
        try {
            await captureSceneFrames(renderer, scene, camera, {
                ...options, width, height, renderTarget: target,
                // In order, one at a time: frames are pushed as they arrive.
                concurrency: 1,
                mapFrame: (rgba) => { smear.push(rgba); return rgba; },
            });
        } finally {
            if (target !== options.renderTarget) target.dispose?.();
        }
        return smear;
    }

    /** `frames`, optional: RGBA8 frames — an array, or one buffer back to back. */
    constructor(width, height, frames) {
        const W = _optional.WebTimeSmear;
        if (!W) throw new Error('THREE.TimeSmear: this wasm build has no WebTimeSmear; rebuild web/pkg');
        this._w = new W(width, height, ArrayBuffer.isView(frames) ? frames : undefined);
        if (Array.isArray(frames)) for (const f of frames) this._w.push(f);
    }

    get width() { return this._w.width; }
    get height() { return this._w.height; }
    get frameCount() { return this._w.frameCount; }
    push(rgba) { this._w.push(rgba); }
    set(params) { return this._w.set(params ?? {}); }
    params() { return this._w.params(); }
    frame(i, look, gain) { return this._w.frame(i, look, gain); }
    imageData(i, look, gain) { return this._w.imageData(i, look, gain); }
    dispose() { this._w?.free?.(); this._w = null; }
}

/** @param {object} options @param {number} frameCount */
function resolveCaptureConcurrency(options, frameCount) {
    const parallel = options.parallel;
    return shimCaptureConcurrency(options.concurrency != null ? Number(options.concurrency) : undefined,
        typeof parallel === 'number' ? parallel : undefined, !!parallel, frameCount);
}

/**
 * Capture a scene animation and encode it to GIF / APNG / WebM.
 * @returns {Promise<import('./video-export.js').VideoExportResult>}
 */
export async function exportSceneVideo(renderer, scene, camera, options = {}) {
    const canvas = renderer?.domElement;
    let width = (options.width | 0) || (canvas?.width | 0);
    let height = (options.height | 0) || (canvas?.height | 0);
    const [fps] = shimCaptureFrames(options.fps | 0, 0, 0, 0);
    const parsed = options.format != null
        ? parseVideoFormat(options.format)
        : { format: VideoFormat.Gif, transparent: false };
    const format = parsed.format;
    const transparent = options.transparent != null ? !!options.transparent : parsed.transparent;

    if (format === VideoFormat.Webm && width > 0 && height > 0) {
        const aligned = alignVideoSize(width, height);
        if (aligned.snapped && !options.strictSize) {
            width = aligned.width;
            height = aligned.height;
        }
    }

    const eventTarget = options.eventTarget
        || (options.emitter && typeof options.emitter.dispatchEvent === 'function' ? options.emitter : null);

    const frames = await captureSceneFrames(renderer, scene, camera, {
        ...options,
        width,
        height,
        fps,
        format,
        transparent,
        eventTarget,
    });
    const exporter = (eventTarget instanceof VideoExporter)
        ? eventTarget.configure({
            width,
            height,
            fps,
            format,
            transparent,
            gifColors: options.gifColors,
            filename: options.filename,
            basename: options.basename,
            onProgress: options.onProgress,
            signal: options.signal,
            strictSize: options.strictSize,
        })
        : new VideoExporter({
            width,
            height,
            fps,
            format,
            transparent,
            gifColors: options.gifColors,
            filename: options.filename,
            basename: options.basename,
            onProgress: options.onProgress,
            signal: options.signal,
            strictSize: options.strictSize,
            eventTarget,
        });
    if (options.worker || options.encodeInWorker) {
        return exporter.encodeInWorker(frames, {
            wasmUrl: options.wasmUrl,
            workerUrl: options.workerUrl,
            worker: options.worker instanceof VideoEncodeWorker ? options.worker : undefined,
            onProgress: options.onProgress,
            signal: options.signal,
            eventTarget: exporter,
        });
    }
    return exporter.encode(frames);
}

/**
 * Capture, encode, and trigger a file download.
 * @returns {Promise<import('./video-export.js').VideoExportResult>}
 */
export async function exportAndDownloadSceneVideo(renderer, scene, camera, options = {}) {
    const result = await exportSceneVideo(renderer, scene, camera, options);
    return result.download(options.filename);
}

/**
 * Bind a renderer/scene/camera and configure a fluent scene export.
 *
 * @example
 * ```js
 * await VideoExporter.from(renderer, scene, camera)
 *   .gif({ transparent: true })
 *   .parallel(3)
 *   .frames(30)
 *   .update((i, n) => { cube.rotation.y = (i / n) * Math.PI * 2; })
 *   .onProgress(({ message }) => setStatus(message))
 *   .download('cube');
 * ```
 */
VideoExporter.from = function from(renderer, scene, camera, options = {}) {
    const api = new VideoExporter(options);
    let frameCount = options.frameCount || options.frames || 0;
    let duration = options.duration || 0;
    let update = typeof options.update === 'function' ? options.update : null;
    let yieldBetween = options.yield !== false;
    let cornerPunch = options.transparentCornerPunch || false;
    let concurrency = resolveCaptureConcurrency(options, 1);

    api.frames = function frames(n) {
        frameCount = n | 0;
        return api;
    };
    api.duration = function durationSec(seconds) {
        duration = Number(seconds) || 0;
        return api;
    };
    api.update = function updateFn(fn) {
        update = fn;
        return api;
    };
    api.yieldBetweenFrames = function yieldBetweenFrames(on = true) {
        yieldBetween = !!on;
        return api;
    };
    api.transparentCornerPunch = function transparentCornerPunch(on = true) {
        cornerPunch = on;
        return api;
    };
    /**
     * Pipeline GPU readbacks across N render targets (1–8).
     * `true` → 2; a number sets concurrency explicitly.
     * @param {boolean|number} [n=true]
     */
    api.parallel = function parallel(n = true) {
        concurrency = resolveCaptureConcurrency({ parallel: n }, 1);
        return api;
    };
    /** Alias for {@link parallel}. @param {number} n */
    api.concurrency = function concurrencyFn(n) {
        concurrency = resolveCaptureConcurrency({ concurrency: n }, 1);
        return api;
    };
    let useWorker = !!(options.worker || options.encodeInWorker);
    api.worker = function worker(on = true) {
        useWorker = !!on;
        return api;
    };

    async function run(doDownload, filenameOverride) {
        const canvas = renderer?.domElement;
        let width = (api._opts.width | 0) || (canvas?.width | 0);
        let height = (api._opts.height | 0) || (canvas?.height | 0);
        if (api._opts.format === VideoFormat.Webm && width > 0 && height > 0) {
            const aligned = alignVideoSize(width, height);
            if (aligned.snapped && !api._opts.strictSize) {
                width = aligned.width;
                height = aligned.height;
            }
        }
        api.size(width, height);
        if (!frameCount && !duration) {
            frameCount = 30; // sensible default for demos / quick exports
        }
        const opts = {
            width,
            height,
            fps: api._opts.fps,
            format: api._opts.format,
            transparent: api._opts.transparent,
            gifColors: api._opts.gifColors,
            filename: filenameOverride || api._opts.filename,
            basename: api._opts.basename,
            frameCount,
            duration,
            frames: frameCount,
            update,
            mapFrame: api._mapFrame,
            transparentCornerPunch: cornerPunch,
            onProgress: api._onProgress,
            signal: api._signal,
            yield: yieldBetween,
            strictSize: api._opts.strictSize,
            concurrency,
            parallel: concurrency > 1,
            encodeInWorker: useWorker,
            wasmUrl: options.wasmUrl,
            workerUrl: options.workerUrl,
            eventTarget: api,
        };
        const result = await exportSceneVideo(renderer, scene, camera, opts);
        return doDownload ? result.download(opts.filename) : result;
    }

    api.export = (overrides) => {
        if (overrides && typeof overrides === 'object') {
            if (overrides.frames != null) frameCount = overrides.frames | 0;
            if (overrides.frameCount != null) frameCount = overrides.frameCount | 0;
            if (overrides.duration != null) duration = Number(overrides.duration) || 0;
            if (typeof overrides.update === 'function') update = overrides.update;
            if (overrides.parallel != null || overrides.concurrency != null) {
                concurrency = resolveCaptureConcurrency(overrides, 1);
            }
            api.configure(overrides);
        }
        return run(false);
    };
    api.download = (filenameOrOverrides) => {
        if (filenameOrOverrides && typeof filenameOrOverrides === 'object') {
            const o = filenameOrOverrides;
            if (o.frames != null) frameCount = o.frames | 0;
            if (o.frameCount != null) frameCount = o.frameCount | 0;
            if (o.duration != null) duration = Number(o.duration) || 0;
            if (typeof o.update === 'function') update = o.update;
            if (o.parallel != null || o.concurrency != null) {
                concurrency = resolveCaptureConcurrency(o, 1);
            }
            api.configure(o);
            return run(true, o.filename);
        }
        return run(true, typeof filenameOrOverrides === 'string' ? filenameOrOverrides : undefined);
    };
    return api;
};

// ---- Pass 5: remaining geometries (LatheGeometry, TubeGeometry,
// ExtrudeGeometry, EdgesGeometry, WireframeGeometry, ShapeGeometry,
// ConvexGeometry, DecalGeometry, TextGeometry, ParametricGeometry).
//
// Each is a thin `extends BufferGeometry` wrapper over the Rust generator
// (src/geometries, bound in src/wasm/generators.rs), whose buffers match
// three.js r165's; `_fillFromWasm` copies them back so three.js code can read
// `attributes` / `index` / `groups`.

/// Flatten `Vector2`s / `Vector3`s (or `[x, y(, z)]` arrays) for a binding.
function _flatPoints(points, dims) {
    const out = new Float64Array(points.length * dims);
    for (let i = 0; i < points.length; i++) {
        out[i * dims] = points[i].x ?? points[i][0];
        out[i * dims + 1] = points[i].y ?? points[i][1];
    }
    if (dims === 3) for (let i = 0; i < points.length; i++) out[i * 3 + 2] = points[i].z ?? points[i][2];
    return out;
}
/// The `WebBufferGeometry` of any geometry the shim knows — a JS
/// BufferGeometry (synced), a built-in (`_w`), or a raw wasm geometry — as
/// `{ wasm, owned }`, `owned` when the caller must free it; null if none.
/// A shim `BoxGeometry` is read as three.js builds it (triangles, no quad
/// polygons), so `EdgesGeometry` / `WireframeGeometry` of one match three.js.
function _wasmSourceOf(geometry) {
    if (!geometry) return null;
    if (geometry instanceof BoxGeometry) {
        const p = geometry.parameters ?? {};
        const w = WebGeometry.threeBox(p.width ?? 1, p.height ?? 1, p.depth ?? 1,
            p.widthSegments ?? 1, p.heightSegments ?? 1, p.depthSegments ?? 1);
        const wasm = w.toBufferGeometry();
        w.free?.();
        return { wasm, owned: true };
    }
    if (typeof geometry._syncWasmFromJs === 'function') {
        if (!geometry.attributes?.position?.array?.length) return null;
        return { wasm: geometry._syncWasmFromJs(), owned: false };
    }
    if (geometry._w?.toBufferGeometry) return { wasm: geometry._w.toBufferGeometry(), owned: true };
    if (geometry.toBufferGeometry) return { wasm: geometry.toBufferGeometry(), owned: true };
    return null;
}

// CapsuleGeometry — three.js r165 (a lathe of two arcs), generated in Rust.
export class CapsuleGeometry extends BufferGeometry {
    constructor(radius = 1, length = 1, capSegments = 4, radialSegments = 8) {
        super();
        this.type = 'CapsuleGeometry';
        this.parameters = { radius, length, capSegments, radialSegments };
        // Counts floored as three.js's: the integer arguments truncate.
        _fillFromWasm(this, WebGeometry.capsule(radius, length, capSegments, radialSegments));
    }
}

// LatheGeometry — three.js r165 `new LatheGeometry(points, segments, phiStart, phiLength)`.
// three.js r165's primitives: each a BufferGeometry with three.js's
// constructor, `type` and `parameters`, its index, attributes and groups
// built in Rust from the same numbers, bit for bit as three.js builds them
// (`tests/primitives_upstream.rs`).
function _primitive(target, type, parameters, args) {
    target.type = type;
    target.parameters = parameters;
    return _fillFromWasm(target, WebGeometry.threePrimitive(type, Float64Array.from(args, Number)));
}
export class BoxGeometry extends BufferGeometry {
    constructor(width = 1, height = 1, depth = 1, widthSegments = 1, heightSegments = 1, depthSegments = 1) {
        super();
        _primitive(this, 'BoxGeometry', { width, height, depth, widthSegments, heightSegments, depthSegments },
            [width, height, depth, widthSegments, heightSegments, depthSegments]);
    }
}
export class SphereGeometry extends BufferGeometry {
    constructor(radius = 1, widthSegments = 32, heightSegments = 16, phiStart = 0, phiLength = _TWO_PI,
                thetaStart = 0, thetaLength = Math.PI) {
        super();
        _primitive(this, 'SphereGeometry',
            { radius, widthSegments, heightSegments, phiStart, phiLength, thetaStart, thetaLength },
            [radius, widthSegments, heightSegments, phiStart, phiLength, thetaStart, thetaLength]);
    }
}
export class PlaneGeometry extends BufferGeometry {
    constructor(width = 1, height = 1, widthSegments = 1, heightSegments = 1) {
        super();
        _primitive(this, 'PlaneGeometry', { width, height, widthSegments, heightSegments },
            [width, height, widthSegments, heightSegments]);
    }
}
export class CylinderGeometry extends BufferGeometry {
    constructor(radiusTop = 1, radiusBottom = 1, height = 1, radialSegments = 32, heightSegments = 1,
                openEnded = false, thetaStart = 0, thetaLength = _TWO_PI) {
        super();
        _primitive(this, 'CylinderGeometry',
            { radiusTop, radiusBottom, height, radialSegments, heightSegments, openEnded, thetaStart, thetaLength },
            [radiusTop, radiusBottom, height, radialSegments, heightSegments, openEnded ? 1 : 0, thetaStart, thetaLength]);
    }
}
export class ConeGeometry extends BufferGeometry {
    constructor(radius = 1, height = 1, radialSegments = 32, heightSegments = 1, openEnded = false,
                thetaStart = 0, thetaLength = _TWO_PI) {
        super();
        // three.js keeps CylinderGeometry's parameter names on a cone.
        _primitive(this, 'ConeGeometry',
            { radiusTop: 0, radiusBottom: radius, height, radialSegments, heightSegments, openEnded, thetaStart, thetaLength },
            [radius, height, radialSegments, heightSegments, openEnded ? 1 : 0, thetaStart, thetaLength]);
        this.parameters.radius = radius;
    }
}
export class TorusGeometry extends BufferGeometry {
    constructor(radius = 1, tube = 0.4, radialSegments = 12, tubularSegments = 48, arc = _TWO_PI) {
        super();
        _primitive(this, 'TorusGeometry', { radius, tube, radialSegments, tubularSegments, arc },
            [radius, tube, radialSegments, tubularSegments, arc]);
    }
}
export class CircleGeometry extends BufferGeometry {
    constructor(radius = 1, segments = 32, thetaStart = 0, thetaLength = _TWO_PI) {
        super();
        _primitive(this, 'CircleGeometry', { radius, segments, thetaStart, thetaLength },
            [radius, segments, thetaStart, thetaLength]);
    }
}
export class RingGeometry extends BufferGeometry {
    constructor(innerRadius = 0.5, outerRadius = 1, thetaSegments = 32, phiSegments = 1, thetaStart = 0,
                thetaLength = _TWO_PI) {
        super();
        _primitive(this, 'RingGeometry',
            { innerRadius, outerRadius, thetaSegments, phiSegments, thetaStart, thetaLength },
            [innerRadius, outerRadius, thetaSegments, phiSegments, thetaStart, thetaLength]);
    }
}
export class TorusKnotGeometry extends BufferGeometry {
    constructor(radius = 1, tube = 0.4, tubularSegments = 64, radialSegments = 8, p = 2, q = 3) {
        super();
        _primitive(this, 'TorusKnotGeometry', { radius, tube, tubularSegments, radialSegments, p, q },
            [radius, tube, tubularSegments, radialSegments, p, q]);
    }
}
export class TetrahedronGeometry extends BufferGeometry {
    constructor(radius = 1, detail = 0) {
        super();
        _primitive(this, 'TetrahedronGeometry', { radius, detail }, [radius, detail]);
    }
}
export class OctahedronGeometry extends BufferGeometry {
    constructor(radius = 1, detail = 0) {
        super();
        _primitive(this, 'OctahedronGeometry', { radius, detail }, [radius, detail]);
    }
}
export class IcosahedronGeometry extends BufferGeometry {
    constructor(radius = 1, detail = 0) {
        super();
        _primitive(this, 'IcosahedronGeometry', { radius, detail }, [radius, detail]);
    }
}
export class DodecahedronGeometry extends BufferGeometry {
    constructor(radius = 1, detail = 0) {
        super();
        _primitive(this, 'DodecahedronGeometry', { radius, detail }, [radius, detail]);
    }
}
export class LatheGeometry extends BufferGeometry {
    constructor(points = [new Vector2(0, -0.5), new Vector2(0.5, 0), new Vector2(0, 0.5)],
                segments = 12, phiStart = 0, phiLength = _TWO_PI) {
        super();
        this.type = 'LatheGeometry';
        this.parameters = { points, segments, phiStart, phiLength };
        // three.js's `Math.floor(segments)`: the integer argument truncates.
        _fillFromWasm(this, WebGeometry.lathe(_flatPoints(points, 2), segments, phiStart, phiLength));
    }
}

// TubeGeometry — three.js r165. The path is any curve (a JS `Curve` subclass
// included, called back from Rust); sampling, Frenet frames and the tube are
// all built in Rust.
export class TubeGeometry extends BufferGeometry {
    constructor(path = new QuadraticBezierCurve3(new Vector3(-1, -1, 0), new Vector3(-1, 1, 0), new Vector3(1, 1, 0)),
                tubularSegments = 64, radius = 1, radialSegments = 8, closed = false) {
        super();
        this.type = 'TubeGeometry';
        this.parameters = { path, tubularSegments, radius, radialSegments, closed };
        const result = WebGeometry.tubeFromCurve(_webCurveOf(path), tubularSegments, radius, radialSegments, closed);
        // three.js exposes the frames it built from: every tangent, then
        // every normal, then every binormal.
        const f = result.frames();
        this.tangents = [];
        this.normals = [];
        this.binormals = [];
        for (let t = 0, n = f.length / 3, b = n + n; t < f.length / 3; t += 3, n += 3, b += 3) {
            this.tangents.push(new Vector3().fromArray(f, t));
            this.normals.push(new Vector3().fromArray(f, n));
            this.binormals.push(new Vector3().fromArray(f, b));
        }
        _fillFromWasm(this, result.geometry());
        result.free();
    }
}

/**
 * threers extension: geometry built by a Blender-style geometry node tree
 * (`threers::geometry_nodes`; see docs/geometry_nodes.md for the nodes and
 * the JSON form). `tree` is that JSON, as an object or a string; the result
 * is realised (instances made real) into one geometry, with the tree's
 * `color` and `uv` attributes. An invalid tree throws, naming the node.
 *
 *     const g = new THREE.GeometryNodesGeometry({
 *         nodes: [
 *             { id: 'ball', type: 'IcoSphere', inputs: { Radius: 1, Subdivisions: 3 } },
 *             { id: 'lumpy', type: 'SetPosition', inputs: { Geometry: { node: 'ball' }, Offset: { node: 'off' } } },
 *             { id: 'noise', type: 'NoiseTexture', inputs: { Scale: 2 } },
 *             { id: 'off', type: 'VectorMath', inputs: { Operation: 'Scale', A: { node: 'n' }, Scale: { node: 'noise' } } },
 *             { id: 'n', type: 'Normal' },
 *         ],
 *         output: { node: 'lumpy' },
 *     });
 */
export class GeometryNodesGeometry extends BufferGeometry {
    constructor(tree) {
        super();
        this.type = 'GeometryNodesGeometry';
        this.parameters = { tree };
        _fillFromWasm(this, WebGeometry.geometryNodes(typeof tree === 'string' ? tree : JSON.stringify(tree)));
        this.computeBoundingSphere();
    }
}

/**
 * threers extension: a geometry node tree with Simulation zones, run frame
 * by frame. `geometry` is a `BufferGeometry` refilled by each `step(dt)`;
 * the zones keep their state between steps, as Blender's do along the
 * timeline.
 *
 *     const sim = new THREE.GeometryNodesSimulation(tree);
 *     const mesh = new THREE.Mesh(sim.geometry, material);
 *     renderer.setAnimationLoop(() => { sim.step(1 / 60); renderer.render(scene, camera); });
 */
export class GeometryNodesSimulation {
    constructor(tree) {
        this._w = new WebGeometryNodesSimulator(typeof tree === 'string' ? tree : JSON.stringify(tree));
        this.geometry = new BufferGeometry();
        this.geometry.type = 'GeometryNodesGeometry';
        _fillFromWasm(this.geometry, this._w.current());
        this.geometry.computeBoundingSphere();
    }

    /** One frame `dt` seconds on (1/60 s by default); returns `geometry`, refilled. */
    step(dt = 0.016666666666666666) {
        _fillFromWasm(this.geometry, this._w.step(dt));
        this.geometry.computeBoundingSphere();
        return this.geometry;
    }

    /** Back to the start. */
    reset() {
        this._w.reset();
        _fillFromWasm(this.geometry, this._w.current());
        return this.geometry;
    }

    get frame() {
        return this._w.frame();
    }

    dispose() {
        this._w.free();
        this.geometry.dispose();
    }
}

// ShapeGeometry / ExtrudeGeometry — three.js r165, generated in Rust
// (`geometries::{ShapeGeometry, ExtrudeGeometry}` over `curves::shapes`).
export class ShapeGeometry extends BufferGeometry {
    constructor(shapes = new Shape([new Vector2(0, 0.5), new Vector2(-0.5, -0.5), new Vector2(0.5, -0.5)]),
                curveSegments = 12) {
        super();
        this.type = 'ShapeGeometry';
        this.parameters = { shapes, curveSegments };
        const list = _wasmShapeList(shapes);
        _fillFromWasm(this, WebGeometry.shapeGeometry(list, curveSegments, Array.isArray(shapes)));
        list.free();
    }
}

/// A custom `options.UVGenerator`: three.js calls it per face on the
/// unindexed vertices as they are built. Rust builds them; this replays the
/// calls over the finished vertices in the same order (cap triangles, then
/// side quads, per shape) and replaces the world UVs.
function _extrudeCustomUVs(geometry, result, uvgen) {
    // Grown face by face, as three.js's `verticesArray` is when it calls.
    const all = result.positions();
    const kinds = result.faceKinds();
    // Per face: the floats built when it calls, its call's arguments, and
    // which of the UVs returned go out (`shimGeomExtrudeUvPlan`).
    const plan = shimGeomExtrudeUvPlan(kinds), n = kinds.length;
    const end = plan.subarray(0, n), a = plan.subarray(n, 2 * n), b = plan.subarray(2 * n, 3 * n);
    const c = plan.subarray(3 * n, 4 * n), d = plan.subarray(4 * n, 5 * n);
    const from = plan.subarray(5 * n, 6 * n), to = plan.subarray(6 * n, 7 * n), picks = plan.subarray(7 * n);
    const vertices = [];
    const uv = [];
    for (let f = 0; f < n; f++) { // glue: marshal
        for (let k = vertices.length; k < end[f]; k++) vertices.push(all[k]); // glue: marshal
        const q = kinds[f] === 3 ? uvgen.generateTopUV(geometry, vertices, a[f], b[f], c[f])
            : uvgen.generateSideWallUV(geometry, vertices, a[f], b[f], c[f], d[f]);
        for (let k = from[f]; k < to[f]; k++) uv.push(q[picks[k]].x, q[picks[k]].y); // glue: marshal
    }
    geometry.setAttribute('uv', new BufferAttribute(new Float32Array(uv), 2));
}

export class ExtrudeGeometry extends BufferGeometry {
    constructor(shapes = new Shape([
        new Vector2(0.5, 0.5), new Vector2(-0.5, 0.5),
        new Vector2(-0.5, -0.5), new Vector2(0.5, -0.5),
    ]), options = {}) {
        super();
        this.type = 'ExtrudeGeometry';
        this.parameters = { shapes, options };
        const steps = options.steps ?? 1;
        const list = _wasmShapeList(shapes);
        // An `extrudePath` is any curve (a JS `Curve` subclass included);
        // Rust samples it as three.js does and builds the sweep.
        const result = options.extrudePath
            ? WebGeometry.extrudeAlongCurve(list, options.curveSegments ?? 12, steps, options.bevelThickness ?? 0.2,
                _webCurveOf(options.extrudePath))
            : WebGeometry.extrude(
                list,
                options.curveSegments ?? 12, steps, options.depth ?? 1,
                options.bevelEnabled ?? true, options.bevelThickness ?? 0.2,
                options.bevelSize ?? NaN, options.bevelOffset ?? 0, options.bevelSegments ?? 3,
            );
        list.free();
        _fillFromWasm(this, result.geometry());
        if (options.UVGenerator) _extrudeCustomUVs(this, result, options.UVGenerator);
        result.free();
    }
}

// ConvexHull — three.js r165 addon (examples/jsm/math/ConvexHull.js). The
// quickhull runs in Rust (`WebConvexHull`, a faithful port, so faces come out
// in three.js's order); this class reads the result back into three.js-shaped
// objects: `vertices` (VertexNode-like `{ point }`), and `faces` with
// `normal`, `midpoint`, `area`, `constant`, `mark` and a half-edge loop
// (`edge`, `next`, `prev`, `twin`, `head()`, `tail()`).
export class ConvexHull {
    constructor() {
        this.tolerance = -1;
        this.faces = [];
        this.newFaces = [];
        this.vertices = [];
        this._w = new WebConvexHull();
    }
    setFromPoints(points) {
        if (points.length >= 4) {
            this._w.setFromPoints(_flatPoints(points, 3));
            this.vertices = points.map((point) => new _HullVertex(point)); // glue: marshal
            this._readFaces();
        }
        return this;
    }
    setFromObject(object) {
        const points = [];
        object.updateMatrixWorld?.(true);
        object.traverse((node) => {
            const attribute = node.geometry?.attributes?.position;
            if (!attribute) return;
            // The positions to world space in Rust (`applyMatrix4`, as three.js).
            const a = Float64Array.from(_attrPacked(attribute)), s = attribute.itemSize || 3;
            _shimScratch().set(node.matrixWorld.elements);
            shimAttrTransformF64(a, s, s, 0, attribute.count, false, 1, 1);
            for (let i = 0; i < a.length; i += s) points.push(new Vector3(a[i], a[i + 1], a[i + 2]));
        });
        return this.setFromPoints(points);
    }
    containsPoint(point) { return this._w.containsPoint(point.x, point.y, point.z); }
    intersectRay(ray, target) {
        const o = ray.origin, d = ray.direction;
        const t = this._w.intersectRay(o.x, o.y, o.z, d.x, d.y, d.z);
        return t === undefined ? null : ray.at(t, target);
    }
    intersectsRay(ray) { return this.intersectRay(ray, new Vector3()) !== null; }
    makeEmpty() { this.faces = []; this.vertices = []; this._w.makeEmpty(); return this; }
    _readFaces() {
        this.tolerance = this._w.tolerance;
        const data = this._w.faceData();
        // Five numbers an edge: head vertex, face, next, previous, twin.
        const he = shimGeomHalfEdges(this._w.faceVertexIndices());
        const faces = [];
        for (let f = 0; f < data.length / 8; f++) faces.push(new _HullFace(data, f));
        const edges = [];
        for (let e = 0; e < he.length; e += 5) edges.push(new _HullHalfEdge(this.vertices[he[e]], faces[he[e + 1]]));
        for (let k = 0; k < edges.length; k++) {
            edges[k].next = edges[he[k * 5 + 2]];
            edges[k].prev = edges[he[k * 5 + 3]];
            edges[k].twin = edges[he[k * 5 + 4]];
        }
        this.faces = faces;
    }
}
/// three.js `ConvexHull`'s `VertexNode`.
class _HullVertex {
    constructor(point) { this.point = point; this.prev = null; this.next = null; this.face = null; }
}
/// three.js `ConvexHull`'s `Face`: normal, midpoint, constant and area from
/// the Rust hull (`faceData()`, eight numbers a face), and its edges.
class _HullFace {
    constructor(data, f) {
        this.normal = new Vector3(data[f * 8], data[f * 8 + 1], data[f * 8 + 2]);
        this.midpoint = new Vector3(data[f * 8 + 3], data[f * 8 + 4], data[f * 8 + 5]);
        this.constant = data[f * 8 + 6];
        this.area = data[f * 8 + 7];
        this.outside = null;
        this.mark = 0;
        this.edge = null;
        this._edges = [];
        this._plane = new Plane().setFromNormalAndCoplanarPoint(this.normal, this.midpoint);
    }
    distanceToPoint(p) { return this._plane.distanceToPoint(p); }
    getEdge(k) { return this._edges[MathUtils.euclideanModulo(k, this._edges.length)]; }
}
/// three.js `ConvexHull`'s `HalfEdge`: made in order round its face.
class _HullHalfEdge {
    constructor(vertex, face) {
        this.vertex = vertex; this.prev = null; this.next = null; this.twin = null; this.face = face;
        face._edges.push(this);
        face.edge ??= this;
    }
    head() { return this.vertex; }
    tail() { return this.prev ? this.prev.vertex : null; }
    length() { const t = this.tail(); return t ? t.point.distanceTo(this.vertex.point) : -1; }
    lengthSquared() { const t = this.tail(); return t ? t.point.distanceToSquared(this.vertex.point) : -1; }
    setTwin(e) { this.twin = e; e.twin = this; return this; }
}

// ConvexGeometry — three.js r165 addon: one triangle per hull face, unindexed,
// face normals; built in Rust from the same quickhull.
export class ConvexGeometry extends BufferGeometry {
    constructor(points = []) {
        super();
        _fillFromWasm(this, WebGeometry.convex(_flatPoints(points, 3)));
    }
}

// ParametricGeometry — sample a u/v function (R²→R³) on a slice×stack grid
// and emit a triangle mesh. Mirrors three.js's signature
// `new ParametricGeometry(func, slices, stacks)`.
/// three.js r165 `ParametricGeometry` (examples/jsm/geometries): the surface
/// `func(u, v, target)` sampled on a `slices` × `stacks` grid, normals from
/// finite differences. The callback is user code, so the calls are made here,
/// in three.js's order; where they are made and the buffers built from the
/// points they give is Rust (`shimGeomParametricSamples`, `shimGeomParametric`).
export class ParametricGeometry extends BufferGeometry {
    constructor(func = (u, v, target) => target.set(u, v, shimGeomParametricDefault(u, v)), slices = 8, stacks = 8) {
        super();
        this.type = 'ParametricGeometry';
        this.parameters = { func, slices, stacks };
        // Every u, then every v, then each call's target: three's p0 for the
        // point, p1 for its neighbours.
        const samples = shimGeomParametricSamples(slices, stacks);
        const us = samples.subarray(0, samples.length / 3);
        const vs = samples.subarray(samples.length / 3, samples.length * 2 / 3);
        const targets = samples.subarray(samples.length * 2 / 3);
        const points = new Float64Array(us.length * 3);
        const p = [new Vector3(), new Vector3()];
        for (let i = 0, at = 0; i < us.length; i++, at += 3) { // glue: marshal
            const t = p[targets[i]];
            func(us[i], vs[i], t);
            t.toArray(points, at);
        }
        _fillFromWasm(this, shimGeomParametric(points, slices, stacks));
    }
}

// DecalGeometry — three.js r165 addon: the mesh's triangles inside the box
// projector, clipped to it, in world space with box-face UVs. Clipping and
// projection run in Rust (`WebGeometry.decal`).
export class DecalGeometry extends BufferGeometry {
    constructor(mesh, position = new Vector3(), orientation = new Euler(), size = new Vector3(1, 1, 1)) {
        super();
        const src = _wasmSourceOf(mesh?.geometry);
        if (!src) return;
        const mw = mesh.matrixWorld?.elements ?? new Matrix4().elements;
        try {
            _fillFromWasm(this, WebGeometry.decal(src.wasm, Float64Array.from(mw),
                new Float64Array([position.x, position.y, position.z]),
                new Float64Array([orientation.x, orientation.y, orientation.z]),
                orientation.order ?? 'XYZ',
                new Float64Array([size.x, size.y, size.z])));
        } finally {
            if (src.owned) src.wasm.free?.();
        }
    }
}

// Font (examples/jsm/loaders/FontLoader.js) — a typeface.js font, parsed and
// laid out in Rust (`loaders::typeface`); `generateShapes` returns Shapes.
export class Font {
    constructor(data) {
        this.isFont = true;
        this.type = 'Font';
        this.data = data;
        this._w = null;
    }
    _wasm() {
        return this._w ??= new WebFont(typeof this.data === 'string' ? this.data : JSON.stringify(this.data));
    }
    generateShapes(text, size = 100) {
        const list = this._wasm().generateShapes(String(text), size);
        const shapes = _shapesFromWasmList(list);
        list.free();
        return shapes;
    }
}

// TextGeometry (examples/jsm/geometries/TextGeometry.js): the font's shapes,
// extruded — three.js's own defaults on top of ExtrudeGeometry's.
export class TextGeometry extends ExtrudeGeometry {
    constructor(text, parameters = {}) {
        const font = parameters.font;
        if (font === undefined) {
            super();
        } else {
            const shapes = font.generateShapes(text, parameters.size);
            if (parameters.depth === undefined && parameters.height !== undefined) {
                console.warn('THREE.TextGeometry: .height is now depreciated. Please use .depth instead');
            }
            parameters.depth = parameters.depth ?? parameters.height ?? 50;
            if (parameters.bevelThickness === undefined) parameters.bevelThickness = 10;
            if (parameters.bevelSize === undefined) parameters.bevelSize = 8;
            if (parameters.bevelEnabled === undefined) parameters.bevelEnabled = false;
            super(shapes, parameters);
        }
        this.type = 'TextGeometry';
    }
}

// EdgesGeometry / WireframeGeometry — three.js r165, generated in Rust
// (src/geometries/edges_geometry.rs) from any source geometry. threers
// extension: a source carrying polygons (`setPolygons`, `inferQuads`,
// `subdivide`) gets its polygon outlines from WireframeGeometry, and
// EdgesGeometry never draws an edge inside one polygon.
function _edgesFromWasm(target, geometry, build) {
    const src = _wasmSourceOf(geometry);
    if (!src) return target;
    try {
        _fillFromWasm(target, build(src.wasm));
    } finally {
        if (src.owned) src.wasm.free?.();
    }
    return target;
}
export class EdgesGeometry extends BufferGeometry {
    constructor(geometry = null, thresholdAngle = 1) {
        super();
        this.type = 'EdgesGeometry';
        this.parameters = { geometry, thresholdAngle };
        if (geometry !== null) _edgesFromWasm(this, geometry, (w) => WebGeometry.edges(w, thresholdAngle));
    }
}
export class WireframeGeometry extends BufferGeometry {
    constructor(geometry = null) {
        super();
        this.type = 'WireframeGeometry';
        this.parameters = { geometry };
        if (geometry !== null) _edgesFromWasm(this, geometry, (w) => WebGeometry.wireframe(w));
    }
}
// ---- Debug helpers (three.js r165) ----
// Each helper's lines — and the filled cone / quad three.js draws for some —
// come from the Rust `helper*` bindings (`src/helpers/three_lines.rs`), already
// in world space: the helper's node is placed so that its world matrix is the
// identity (under its parent's inverse when it has a parent other than the
// Scene), and its geometry is recomputed from the light / camera / object it
// shows, on `update()` and, for the helpers three.js refreshes every frame, at
// each sync.
const _HELPER_IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
/// An object's world matrix as 16 numbers (identity for none).
function _helperWorld(obj) {
    if (!obj?.matrixWorld) return _HELPER_IDENTITY;
    obj.updateWorldMatrix(true, false);
    return Array.from(obj.matrixWorld.elements);
}
function _helperWorldPosition(obj) {
    const e = _helperWorld(obj);
    return [e[12], e[13], e[14]];
}
function _helperSameArray(a, b) {
    return a?.length === b.length && shimSameNumbers(a, b, b.length);
}
/// Base: a LineSegments drawing world-space lines from Rust. `_helperCompute()`
/// returns a `WebHelperGeometry` (or null); `fill` options make a translucent
/// / back-faced Mesh part for the triangles, an internal child of the helper.
class _RustLineHelper extends LineSegments {
    constructor(color, fill = null) {
        // three.js's helpers are all `toneMapped: false`.
        super(new BufferGeometry(), new LineBasicMaterial({ color: color ?? 0xffffff, toneMapped: false }));
        this.matrixAutoUpdate = false;
        this._worldSpaceLines = true;
        this._helperParts = [];
        this._fillOptions = fill;
    }
    _helperApply(hg) {
        const lines = hg ? new Float32Array(hg.lines) : new Float32Array(0);
        const colors = hg ? new Float32Array(hg.colors) : new Float32Array(0);
        const mesh = hg ? new Float32Array(hg.mesh) : new Float32Array(0);
        hg?.free?.();
        const g = this.geometry;
        const sameLines = _helperSameArray(g.attributes.position?.array, lines)
            && (colors.length ? _helperSameArray(g.attributes.color?.array, colors) : !g.attributes.color);
        if (!sameLines) {
            g.setAttribute('position', new BufferAttribute(lines, 3));
            if (colors.length) g.setAttribute('color', new BufferAttribute(colors, 3));
            else g.deleteAttribute('color');
        }
        if (this._fillOptions && mesh.length) this._helperFill(mesh);
    }
    /// The translucent part: made the first time, its triangles replaced
    /// when they change.
    _helperFill(mesh) {
        const fill = this._helperParts[0];
        if (fill) {
            if (!_helperSameArray(fill.geometry.attributes.position.array, mesh)) {
                fill.geometry.setAttribute('position', new BufferAttribute(mesh, 3));
            }
            return;
        }
        const fg = new BufferGeometry();
        fg.setAttribute('position', new BufferAttribute(mesh, 3));
        const part = new Mesh(fg, new MeshBasicMaterial(this._fillOptions));
        part.parent = this;
        this._helperParts.push(part);
        this._dirty(_D_CHILDREN);
    }
    _helperCompute() { return null; }
    update() { this._helperApply(this._helperCompute()); return this; }
    /// The helpers three.js recomputes in `updateMatrixWorld`, or whose matrix
    /// *is* their subject's, are recomputed at each sync.
    _helperSync() { if (this._autoUpdate) this.update(); }
    dispose() {}
    // ---- mirror: world-space lines ----
    _mirrorExtraChildren() { return this._helperParts; }
    /// World identity: the inverse of the parent's world matrix (identity
    /// under the Scene, or with no parent).
    _helperLocal() {
        const p = this.parent;
        if (!p || p.isScene || !p.matrixWorld) return _HELPER_IDENTITY;
        p.updateWorldMatrix(true, false);
        return Array.from(_o3dM.copy(p.matrixWorld).invert().elements);
    }
    _mirrorTransform(w, h, m) {
        const local = this._helperLocal();
        w.setLocalMatrix(h, Float32Array.from(local));
        m.matrix = local;
    }
    _mirrorPolled() { return true; }
    _mirrorBeforeSync() { this._helperSync(); }
    _mirrorPoll(_w, _h, m) {
        if (!_sameNumbers(m.matrix, this._helperLocal())) this._dirty(_D_TRS);
    }
}
function _helperLightColor(light) {
    return light?.color ?? 0xffffff;
}

export class DirectionalLightHelper extends _RustLineHelper {
    constructor(light, size = 1, color) {
        super(color ?? _helperLightColor(light));
        this.light = light;
        this.size = size;
        this.color = color;
        this.type = 'DirectionalLightHelper';
        this._autoUpdate = true;
        this.update();
    }
    _helperCompute() {
        if (!this.light) return null;
        const [tx, ty, tz] = _helperWorldPosition(this.light.target);
        return helperDirectionalLight(new Float64Array(_helperWorld(this.light)), tx, ty, tz, this.size);
    }
}
export class HemisphereLightHelper extends _RustLineHelper {
    constructor(light, size = 1, color) {
        super(0xffffff);
        this.light = light;
        this.size = size;
        this.color = color;
        this.type = 'HemisphereLightHelper';
        this._autoUpdate = true;
        this.update();
    }
    _helperCompute() {
        if (!this.light) return null;
        const sky = _color(this.color ?? this.light.color ?? 0xffffff);
        const ground = _color(this.color ?? this.light.groundColor ?? 0xffffff);
        return helperHemisphereLight(new Float64Array(_helperWorld(this.light)), this.size, sky, ground);
    }
}
export class PointLightHelper extends _RustLineHelper {
    constructor(light, sphereSize = 1, color) {
        super(color ?? _helperLightColor(light));
        this.light = light;
        this.sphereSize = sphereSize;
        this.color = color;
        this.type = 'PointLightHelper';
        this._autoUpdate = true;
        this.update();
    }
    _helperCompute() {
        if (!this.light) return null;
        return helperPointLight(new Float64Array(_helperWorld(this.light)), this.sphereSize);
    }
}
export class SpotLightHelper extends _RustLineHelper {
    constructor(light, color) {
        super(color ?? _helperLightColor(light));
        this.light = light;
        this.color = color;
        this.type = 'SpotLightHelper';
        this._autoUpdate = true;
        this.update();
    }
    _helperCompute() {
        if (!this.light) return null;
        const [tx, ty, tz] = _helperWorldPosition(this.light.target);
        return helperSpotLight(new Float64Array(_helperWorld(this.light)), tx, ty, tz,
            this.light.distance ?? 0, this.light.angle ?? shimSpotLightDefaultAngle());
    }
}
/// A camera's projection matrix, rebuilt from its parameters the way its
/// `updateProjectionMatrix` does (the shim's cameras keep none in JS).
function _helperProjection(camera) {
    const view = camera.view?.enabled
        ? new Float64Array([camera.view.fullWidth, camera.view.fullHeight, camera.view.offsetX,
            camera.view.offsetY, camera.view.width, camera.view.height])
        : undefined;
    if (camera.isOrthographicCamera || (camera.left !== undefined && camera.fov === undefined)) {
        return helperOrthographicProjection(camera.left, camera.right, camera.top, camera.bottom,
            camera.near, camera.far, camera.zoom ?? 1, view);
    }
    const filmWidth = shimFilmWidth(camera.filmGauge ?? 35, camera.aspect ?? 1);
    return helperPerspectiveProjection(camera.fov ?? 50, camera.aspect ?? 1, camera.near ?? 0.1,
        camera.far ?? 2000, camera.zoom ?? 1, camera.filmOffset ?? 0, filmWidth, view);
}
export class CameraHelper extends _RustLineHelper {
    constructor(camera) {
        super(0xffffff);
        this.camera = camera;
        this.type = 'CameraHelper';
        this._autoUpdate = true;
        this._colors = [new Color(0xffaa00), new Color(0xff0000), new Color(0x00aaff),
            new Color(0xffffff), new Color(0x333333)];
        this.update();
    }
    setColors(frustum, cone, up, target, cross) {
        this._colors = [frustum, cone, up, target, cross];
        return this.update();
    }
    _helperCompute() {
        if (!this.camera) return null;
        const [f, c, u, t, x] = this._colors.map((col) => _color(col)); // glue: marshal
        return helperCamera(_helperProjection(this.camera), new Float64Array(_helperWorld(this.camera)), f, c, u, t, x);
    }
}
export class ArrowHelper extends _RustLineHelper {
    constructor(dir = new Vector3(0, 0, 1), origin = new Vector3(0, 0, 0), length = 1, color = 0xffff00,
                headLength, headWidth) {
        super(color, { color, toneMapped: false });
        this.type = 'ArrowHelper';
        this.matrixAutoUpdate = true;
        this.position.copy(origin);
        this._autoUpdate = true;
        this.setDirection(dir);
        this.setLength(length, headLength, headWidth);
    }
    setDirection(dir) {
        const [x, y, z, w] = helperArrowQuaternion(dir.x, dir.y, dir.z);
        this.quaternion.set(x, y, z, w);
        return this.update();
    }
    /// `headLength` defaults to a fifth of the length, `headWidth` to a fifth
    /// of the head's length.
    setLength(length, headLength, headWidth) {
        shimArrowHead(length, headLength, headWidth);
        const s = _shimScratch();
        this._length = length; this._headLength = s[0]; this._headWidth = s[1];
        return this.update();
    }
    setColor(color) {
        this.material = new LineBasicMaterial({ color, toneMapped: false });
        this._fillOptions = { color, toneMapped: false };
        if (this._helperParts[0]) this._helperParts[0].material = new MeshBasicMaterial(this._fillOptions);
        return this;
    }
    _helperCompute() {
        if (this._length === undefined) return null;
        return helperArrow(new Float64Array(_helperWorld(this)), this._length, this._headLength, this._headWidth);
    }
}
export class PlaneHelper extends _RustLineHelper {
    constructor(plane, size = 1, hex = 0xffff00) {
        super(hex, { color: hex, opacity: 0.2, transparent: true, depthWrite: false });
        this.type = 'PlaneHelper';
        this.plane = plane;
        this.size = size;
        this._autoUpdate = true;
        this.update();
    }
    _helperCompute() {
        if (!this.plane) return null;
        const n = this.plane.normal;
        return helperPlane(n.x, n.y, n.z, this.plane.constant, this.size);
    }
}
/// three.js `getBoneList`: `object` and its descendants that are bones.
function _helperBoneList(object) {
    const out = [];
    object?.traverse?.((o) => { if (o.isBone === true) out.push(o); });
    return out;
}
export class SkeletonHelper extends _RustLineHelper {
    constructor(object) {
        super(0xffffff);
        this.isSkeletonHelper = true;
        this.type = 'SkeletonHelper';
        this.root = object;
        this.bones = _helperBoneList(object);
        this._autoUpdate = true;
        this.update();
    }
    _helperCompute() {
        if (!this.root) return null;
        const worlds = new Float64Array(this.bones.flatMap((b) => Array.from(_helperWorld(b))));
        // A parent that is not a bone is not in the list: -1, as three.js has it.
        const parents = new Int32Array(this.bones.map((b) => this.bones.indexOf(b.parent))); // glue: marshal
        return helperSkeleton(new Float64Array(_helperWorld(this.root)), worlds, parents);
    }
}
export class BoxHelper extends _RustLineHelper {
    constructor(object, color = 0xffff00) {
        super(color);
        this.object = object;
        this.type = 'BoxHelper';
        this.update();
    }
    setFromObject(object) { this.object = object; return this.update(); }
    _helperCompute() {
        if (!this.object) return null;
        const worlds = [], positions = [], counts = [];
        this.object.traverse((node) => {
            const g = node.geometry;
            if (!g || node._worldSpaceLines) return;
            const pos = _attrPacked(g.attributes?.position)
                ?? (g._w?.toBufferGeometry ? g._w.toBufferGeometry().getAttributeArray('position') : null);
            if (!pos?.length) return;
            worlds.push(..._helperWorld(node));
            for (let i = 0; i < pos.length; i++) positions.push(pos[i]);
            counts.push(pos.length);
        });
        return helperBoxOfObjects(new Float64Array(worlds), new Float32Array(positions), new Uint32Array(counts));
    }
}
export class Box3Helper extends _RustLineHelper {
    constructor(box, color = 0xffff00) {
        super(color);
        this.box = box;
        this.type = 'Box3Helper';
        this._autoUpdate = true;
        this.update();
    }
    _helperCompute() {
        const b = this.box;
        if (!b || b.isEmpty?.()) return null;
        const min = b.min, max = b.max;
        return helperBox3(new Float64Array([min.x, min.y, min.z]), new Float64Array([max.x, max.y, max.z]));
    }
}
export class VertexNormalsHelper extends _RustLineHelper {
    constructor(object, size = 1, color = 0xff0000) {
        super(color);
        this.object = object;
        this.size = size;
        this.type = 'VertexNormalsHelper';
        this.update();
    }
    _helperCompute() {
        const g = this.object?.geometry;
        if (!g) return null;
        const src = g.attributes?.position ? g : geometryToBufferGeometry(g);
        const pos = _attrPacked(src?.attributes?.position), nrm = _attrPacked(src?.attributes?.normal);
        if (!pos || !nrm) return null;
        return helperVertexNormals(new Float64Array(_helperWorld(this.object)), new Float32Array(pos), new Float32Array(nrm), this.size);
    }
}
export class RectAreaLightHelper extends _RustLineHelper {
    constructor(light, color) {
        super(0xffffff, { side: BackSide });
        this.light = light;
        this.color = color;
        this.type = 'RectAreaLightHelper';
        this._autoUpdate = true;
        this._lastColor = null;
        this.update();
    }
    update() {
        if (this.light) {
            const c = this.color !== undefined
                ? this.color
                : (() => { const [r, g, b] = helperRectAreaLightColor(_color(this.light.color ?? 0xffffff), this.light.intensity ?? 1); return { r, g, b }; })();
            const key = typeof c === 'object' ? `${c.r},${c.g},${c.b}` : String(c);
            if (key !== this._lastColor) {
                this._lastColor = key;
                this.material = new LineBasicMaterial({ color: c });
                this._fillOptions = { side: BackSide, color: c };
                if (this._helperParts[0]) this._helperParts[0].material = new MeshBasicMaterial(this._fillOptions);
            }
        }
        return super.update();
    }
    _helperCompute() {
        if (!this.light) return null;
        return helperRectAreaLight(new Float64Array(_helperWorld(this.light)), this.light.width ?? 10, this.light.height ?? 10);
    }
}

// ---- Pass 6: loaders + EventDispatcher mixin ----
//
// EventDispatcher: three.js's tiny pub/sub. Used by loaders for progress, by
// the renderer for context-lost events, by Object3D subclasses for selection
// events, etc. Apply via Object.assign(MyClass.prototype, EventDispatcherMixin).

export const EventDispatcherMixin = {
    addEventListener(type, listener) {
        if (!this._listeners) this._listeners = {};
        (this._listeners[type] = this._listeners[type] || []).push(listener);
    },
    hasEventListener(type, listener) {
        return !!(this._listeners && this._listeners[type] && this._listeners[type].includes(listener));
    },
    removeEventListener(type, listener) {
        if (!this._listeners || !this._listeners[type]) return;
        this._listeners[type] = this._listeners[type].filter(l => l !== listener);
    },
    dispatchEvent(event) {
        if (!this._listeners || !this._listeners[event.type]) return;
        const ls = this._listeners[event.type].slice();
        event.target = this;
        for (const l of ls) l.call(this, event);
    },
};
export class EventDispatcher {}
Object.assign(EventDispatcher.prototype, EventDispatcherMixin);

// LoadingManager: tracks in-flight requests + global progress callbacks.
export class LoadingManager {
    constructor(onLoad, onProgress, onError) {
        this.onLoad = onLoad; this.onProgress = onProgress; this.onError = onError;
        this._loading = 0; this._loaded = 0; this._total = 0;
    }
    itemStart(url) { this._loading++; this._total++; this.onProgress?.(url, this._loaded, this._total); }
    itemEnd(url)   { this._loading--; this._loaded++; this.onProgress?.(url, this._loaded, this._total); if (this._loading === 0) this.onLoad?.(); }
    itemError(url) { this.onError?.(url); }
}
const DefaultLoadingManager = new LoadingManager();
export { DefaultLoadingManager };

// Tiny shared Loader base — provides .load(), .loadAsync(), .setPath(), etc.
class _Loader {
    constructor(manager = DefaultLoadingManager) {
        this.manager = manager;
        this.path = ''; this.resourcePath = ''; this.crossOrigin = 'anonymous';
        this.withCredentials = false;
        this.requestHeader = {};
    }
    setWithCredentials(v) { this.withCredentials = v; return this; }
    setPath(p) { this.path = p; return this; }
    setResourcePath(p) { this.resourcePath = p; return this; }
    setCrossOrigin(co) { this.crossOrigin = co; return this; }
    setRequestHeader(h) { this.requestHeader = h; return this; }
    loadAsync(url, onProgress) {
        return new Promise((resolve, reject) => this.load(url, resolve, onProgress, reject));
    }
}

export class FileLoader extends _Loader {
    constructor(manager) { super(manager); this.responseType = ''; this.mimeType = ''; }
    setResponseType(t) { this.responseType = t; return this; }
    setMimeType(t) { this.mimeType = t; return this; }
    async load(url, onLoad, _onProgress, onError) {
        try {
            this.manager.itemStart(url);
            const res = await fetch(this.path + url, {
                headers: this.requestHeader,
                credentials: this.withCredentials ? 'include' : 'same-origin',
            });
            if (!res.ok) throw new Error(`${res.status} ${res.statusText}`);
            let data;
            if (this.responseType === 'arraybuffer') data = await res.arrayBuffer();
            else if (this.responseType === 'blob')   data = await res.blob();
            else if (this.responseType === 'json')   data = await res.json();
            else data = await res.text();
            onLoad?.(data);
            this.manager.itemEnd(url);
        } catch (e) {
            onError?.(e); this.manager.itemError(url); this.manager.itemEnd(url);
        }
    }
}

/// A canvas to draw video frames through: the page's kind, or in a worker an
/// OffscreenCanvas; null where there is neither.
function _frameCanvas() {
    if (typeof document !== 'undefined') return document.createElement('canvas');
    if (typeof OffscreenCanvas === 'function') return new OffscreenCanvas(1, 1);
    return null;
}

/// A 2D canvas for reading pixels back: an OffscreenCanvas where there is one
/// (always, in a worker), else a detached <canvas>.
function _scratchCanvas(width, height) {
    return typeof OffscreenCanvas === 'function'
        ? new OffscreenCanvas(width, height)
        : Object.assign(document.createElement('canvas'), { width, height });
}

export class ImageLoader extends _Loader {
    load(url, onLoad, _onProgress, onError) {
        this.manager.itemStart(url);
        // In a worker there is no Image: fetch and decode to an ImageBitmap,
        // which drawImage and texture uploads take as they take an image.
        if (typeof Image === 'undefined') {
            const done = { src: this.path + url };
            fetch(this.path + url, { mode: 'cors', credentials: this.crossOrigin === 'use-credentials' ? 'include' : 'same-origin' })
                .then((r) => { if (!r.ok) throw new Error(`${r.status} ${r.statusText}: ${r.url}`); return r.blob(); })
                .then((b) => createImageBitmap(b, { premultiplyAlpha: 'none', colorSpaceConversion: 'none' }))
                .then((bmp) => { Object.defineProperty(bmp, 'naturalWidth', { value: bmp.width }); Object.defineProperty(bmp, 'naturalHeight', { value: bmp.height }); onLoad?.(bmp); this.manager.itemEnd(url); })
                .catch((e) => { onError?.(e); this.manager.itemError(url); this.manager.itemEnd(url); });
            return done;
        }
        const img = new Image();
        img.crossOrigin = this.crossOrigin;
        img.onload = () => { onLoad?.(img); this.manager.itemEnd(url); };
        img.onerror = (e) => { onError?.(e); this.manager.itemError(url); this.manager.itemEnd(url); };
        img.src = this.path + url;
        return img;
    }
}

export class TextureLoader extends _Loader {
    load(url, onLoad, _onProgress, onError) {
        const tex = new Texture();
        // We delegate image fetching to ImageLoader and copy the decoded image
        // bytes into a DataTexture once it lands. For now this returns the
        // Texture eagerly so user code that does `material.map = loader.load(...)`
        // works — the texture's bytes get populated asynchronously.
        new ImageLoader(this.manager).load(url, (img) => {
            try {
                const c = _scratchCanvas(img.width, img.height);
                const ctx = c.getContext('2d');
                ctx.drawImage(img, 0, 0);
                const data = ctx.getImageData(0, 0, img.width, img.height).data;
                tex._w = new WebDataTexture(img.width, img.height, new Uint8Array(data));
                tex.image = img;
                tex.needsUpdate = true;
                onLoad?.(tex);
            } catch (e) { onError?.(e); }
        }, undefined, onError);
        return tex;
    }
}

// Minimal JSON loaders so user code calling `.load(...)` returns sensibly.
export class FontLoader extends _Loader {
    load(url, onLoad, onProgress, onError) {
        const loader = new FileLoader(this.manager);
        loader.setPath(this.path);
        loader.setRequestHeader(this.requestHeader);
        loader.load(url, (text) => {
            let font;
            try { font = this.parse(typeof text === 'string' ? JSON.parse(text) : text); } catch (e) { onError?.(e); return; }
            onLoad?.(font);
        }, onProgress, onError);
    }
    parse(json) { return new Font(json); }
}
export class MaterialLoader extends _Loader {
    load(url, onLoad, _onProgress, onError) { new FileLoader(this.manager).load(url, onLoad, undefined, onError); }
}
// Real BufferGeometryLoader. Parses the three.js BufferGeometry JSON shape:
//   { data: { attributes: { position: {itemSize, type, array}, ... },
//             index: { type, array } } }
// Returns a BufferGeometry instance suitable for `new Mesh(geom, mat)`.
export class BufferGeometryLoader extends _Loader {
    load(url, onLoad, _onProgress, onError) {
        new FileLoader(this.manager).load(url, (text) => {
            try {
                const json = (typeof text === 'string') ? JSON.parse(text) : text;
                onLoad?.(this.parse(json));
            } catch (e) { onError?.(e); }
        }, undefined, onError);
    }
    parse(json) {
        const g = new BufferGeometry();
        const data = json.data || json;
        const attrs = data.attributes || {};
        for (const name of Object.keys(attrs)) { // glue: marshal
            const a = attrs[name];
            const Ctor = _typedArrayByName(a.type) || Float32Array;
            const arr = new Ctor(a.array);
            g.setAttribute(name, new BufferAttribute(arr, a.itemSize));
        }
        if (data.index) {
            const Ctor = _typedArrayByName(data.index.type) || Uint32Array;
            const idxArr = new Ctor(data.index.array);
            g.setIndex(new Uint32Array(idxArr));
        }
        if (json.uuid) g.uuid = json.uuid;
        if (json.name) g.name = json.name;
        return g;
    }
}
const _TYPED_ARRAYS_BY_NAME = {
    Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, Float32Array, Float64Array,
};
function _typedArrayByName(name) {
    return Object.hasOwn(_TYPED_ARRAYS_BY_NAME, name) ? _TYPED_ARRAYS_BY_NAME[name] : null;
}
// Real ObjectLoader. Parses three.js's Scene JSON: geometries[], materials[],
// images[]/textures[], object{ children[] }. We support a useful subset:
// BufferGeometry data, common materials (basic/standard/lambert/phong/normal),
// and Mesh/Group/Object3D nodes with position/rotation/scale/quaternion.
export class ObjectLoader extends _Loader {
    load(url, onLoad, _onProgress, onError) {
        new FileLoader(this.manager).load(url, (text) => {
            try {
                const json = (typeof text === 'string') ? JSON.parse(text) : text;
                onLoad?.(this.parse(json));
            } catch (e) { onError?.(e); }
        }, undefined, onError);
    }
    parse(json) {
        const geomById = {};
        const bgLoader = new BufferGeometryLoader(this.manager);
        for (const gd of (json.geometries || [])) {
            // three.js wraps the actual attribute shape in `data` for BufferGeometry.
            geomById[gd.uuid] = bgLoader.parse(gd);
        }
        const matById = {};
        for (const md of (json.materials || [])) {
            matById[md.uuid] = _parseMaterialJson(md);
        }
        const root = _parseObjectJson(json.object || json, geomById, matById);
        return root;
    }
}
function _parseMaterialJson(md) {
    const opts = {};
    if (md.color !== undefined) opts.color = md.color;
    if (md.emissive !== undefined) opts.emissive = md.emissive;
    if (md.roughness !== undefined) opts.roughness = md.roughness;
    if (md.metalness !== undefined) opts.metalness = md.metalness;
    if (md.opacity !== undefined) opts.opacity = md.opacity;
    if (md.transparent !== undefined) opts.transparent = md.transparent;
    if (md.side !== undefined) opts.side = md.side;
    if (md.wireframe !== undefined) opts.wireframe = md.wireframe;
    if (md.vertexColors !== undefined) opts.vertexColors = md.vertexColors;
    const Ctor = {
        MeshBasicMaterial, MeshLambertMaterial, MeshPhongMaterial, MeshStandardMaterial, MeshPhysicalMaterial,
        MeshNormalMaterial, MeshDepthMaterial, MeshToonMaterial, LineBasicMaterial, PointsMaterial,
    }[md.type] ?? MeshStandardMaterial;
    // The normal and depth materials take none of these options.
    return new Ctor(Ctor === MeshNormalMaterial || Ctor === MeshDepthMaterial ? undefined : opts);
}
function _parseObjectJson(od, geomById, matById) {
    let obj;
    const matRef = (typeof od.material === 'string') ? matById[od.material]
                 : Array.isArray(od.material) ? od.material.map(u => matById[u])
                 : null;
    const geomRef = od.geometry ? geomById[od.geometry] : null;
    switch (od.type) {
        case 'Mesh':
            obj = new Mesh(geomRef, matRef || new MeshStandardMaterial());
            break;
        case 'Group':
            obj = new Group();
            break;
        case 'Scene':
            obj = new Scene();
            break;
        case 'PerspectiveCamera':
            obj = new PerspectiveCamera(od.fov, od.aspect, od.near, od.far);
            break;
        case 'OrthographicCamera':
            obj = new OrthographicCamera(od.left, od.right, od.top, od.bottom, od.near, od.far);
            break;
        case 'AmbientLight':
            obj = new AmbientLight(od.color, od.intensity);
            break;
        case 'DirectionalLight':
            obj = new DirectionalLight(od.color, od.intensity);
            break;
        case 'PointLight':
            obj = new PointLight(od.color, od.intensity, od.distance, od.decay);
            break;
        case 'Object3D':
        default:
            obj = new Object3D();
            break;
    }
    if (od.name) obj.name = od.name;
    // three.js serializes object transforms as a flat 4×4 matrix (column-major),
    // decomposed as three.js's ObjectLoader does.
    if (Array.isArray(od.matrix) && od.matrix.length === 16 && obj.matrix) {
        obj.matrix.fromArray(od.matrix);
        if (od.matrixAutoUpdate !== undefined) obj.matrixAutoUpdate = od.matrixAutoUpdate;
        if (obj.matrixAutoUpdate) obj.matrix.decompose(obj.position, obj.quaternion, obj.scale);
    } else {
        if (od.position) obj.position.fromArray(od.position);
        if (od.rotation) obj.rotation.fromArray(od.rotation);
        if (od.quaternion) obj.quaternion.fromArray(od.quaternion);
        if (od.scale) obj.scale.fromArray(od.scale);
    }
    if (od.visible !== undefined) obj.visible = od.visible;
    if (od.layers !== undefined) obj.layers.mask = od.layers;
    for (const cd of (od.children || [])) {
        const c = _parseObjectJson(cd, geomById, matById);
        if (obj instanceof Scene) obj.add(c);
        else if (obj instanceof Group) obj.add(c);
        else if (obj instanceof Object3D) obj.add(c);
    }
    return obj;
}
export class AnimationLoader extends _Loader {
    load(url, onLoad, _onProgress, onError) { new FileLoader(this.manager).load(url, onLoad, undefined, onError); }
}
export class AudioLoader extends _Loader {
    load(url, onLoad, _onProgress, onError) {
        const fl = new FileLoader(this.manager); fl.setResponseType('arraybuffer');
        fl.load(url, onLoad, undefined, onError);
    }
}
export class CubeTextureLoader extends _Loader {
    load(urls, onLoad, _onProgress, onError) {
        if (!Array.isArray(urls)) urls = [urls, urls, urls, urls, urls, urls];
        const tex = new CubeTexture();
        const loads = urls.map((u) => new Promise((done) => new ImageLoader(this.manager).load(u, done, undefined, onError))); // glue: marshal
        Promise.all(loads).then((imgs) => {
            // three.js's `CubeTextureLoader` marks the result sRGB.
            tex.images = imgs; tex.colorSpace = 'srgb'; tex.needsUpdate = true; onLoad?.(tex);
        });
        return tex;
    }
}
// ---- GLTFLoader ----
//
// three.js r165 `GLTFLoader`. The parser is Rust's (`WebGltfParser`: three.js's
// GLTFParser ported to `src/loaders/gltf`), and it builds every object as a
// node of the scene graph the shim mirrors into — the hidden graph, which a
// node leaves (moved, not copied) when its object is added to a Scene. It
// decodes Draco, meshopt, quantized and sparse accessors, PNG and KTX2 too.
// This side fetches what the file names by URI, decodes other images with the
// browser's decoder, and wraps the nodes the parser made in three.js objects:
// `Group`/`Mesh`/`SkinnedMesh`/`Bone`/cameras/lights/`InstancedMesh`, the
// materials and textures they use, and the `AnimationClip`s.

/// three.js `InterpolateLinear` / `InterpolateDiscrete` (CUBICSPLINE tracks
/// keep the default and get three.js's own interpolant).
const _GLTF_INTERPOLATION = { LINEAR: 2301, STEP: 2300, CUBICSPLINE: 2301 };

/// The extensions three.js's parser lists as `parser.extensions` (plugins
/// registered by default, plus those enabled by `extensionsUsed`).
const _GLTF_PLUGIN_NAMES = [
    'KHR_materials_clearcoat', 'KHR_materials_dispersion', 'KHR_texture_basisu', 'EXT_texture_webp',
    'EXT_texture_avif', 'KHR_materials_sheen', 'KHR_materials_transmission', 'KHR_materials_volume',
    'KHR_materials_ior', 'KHR_materials_emissive_strength', 'KHR_materials_specular',
    'KHR_materials_iridescence', 'KHR_materials_anisotropy', 'EXT_materials_bump', 'KHR_lights_punctual',
    'EXT_meshopt_compression', 'EXT_mesh_gpu_instancing',
];
const _GLTF_USED_EXTENSIONS = ['KHR_materials_unlit', 'KHR_draco_mesh_compression', 'KHR_texture_transform', 'KHR_mesh_quantization'];

/// three.js r165's defaults for what a material class has and a glTF material
/// may leave unset (the shim's material classes define fewer properties).
const _GLTF_BASE_DEFAULTS = {
    side: 0, opacity: 1, transparent: false, alphaTest: 0, depthTest: true, depthWrite: true, colorWrite: true,
    visible: true, blending: 1, toneMapped: true, vertexColors: false, alphaHash: false, alphaToCoverage: false, premultipliedAlpha: false,
    dithering: false, forceSinglePass: false, shadowSide: null, clippingPlanes: null,
    clipIntersection: false, clipShadows: false, precision: null, fog: true,
};
const _GLTF_MATERIAL_DEFAULTS = {
    MeshStandardMaterial: {
        roughness: 1, metalness: 0, map: null, lightMap: null, lightMapIntensity: 1, aoMap: null, aoMapIntensity: 1,
        emissive: () => new Color(0, 0, 0), emissiveIntensity: 1, emissiveMap: null, bumpMap: null, bumpScale: 1,
        normalMap: null, normalMapType: 0, normalScale: () => new Vector2(1, 1), displacementMap: null,
        displacementScale: 1, displacementBias: 0, roughnessMap: null, metalnessMap: null, alphaMap: null,
        envMap: null, envMapRotation: () => new Euler(0, 0, 0), envMapIntensity: 1, wireframeLinewidth: 1,
        wireframeLinecap: 'round', wireframeLinejoin: 'round', flatShading: false,
    },
    MeshPhysicalMaterial: {
        clearcoat: 0, clearcoatMap: null, clearcoatRoughness: 0, clearcoatRoughnessMap: null,
        clearcoatNormalScale: () => new Vector2(1, 1), clearcoatNormalMap: null, ior: 1.5, reflectivity: 0.5,
        dispersion: 0, iridescence: 0, iridescenceMap: null, iridescenceIOR: 1.3,
        iridescenceThicknessRange: () => [100, 400], iridescenceThicknessMap: null, sheen: 0,
        sheenColor: () => new Color(0, 0, 0), sheenColorMap: null, sheenRoughness: 1, sheenRoughnessMap: null,
        transmission: 0, transmissionMap: null, thickness: 0, thicknessMap: null, attenuationDistance: Infinity,
        attenuationColor: () => new Color(1, 1, 1), specularIntensity: 1, specularIntensityMap: null,
        specularColor: () => new Color(1, 1, 1), specularColorMap: null, anisotropy: 0, anisotropyRotation: 0,
        anisotropyMap: null,
    },
    MeshBasicMaterial: {
        map: null, lightMap: null, lightMapIntensity: 1, aoMap: null, aoMapIntensity: 1, specularMap: null,
        alphaMap: null, envMap: null, envMapRotation: () => new Euler(0, 0, 0), combine: 0, reflectivity: 1,
        refractionRatio: 0.98, wireframeLinewidth: 1, wireframeLinecap: 'round', wireframeLinejoin: 'round',
    },
    PointsMaterial: { map: null, alphaMap: null, size: 1, sizeAttenuation: true },
    LineBasicMaterial: { map: null, linewidth: 1, linecap: 'round', linejoin: 'round' },
};

/// Whether the browser decodes WebP and AVIF (three.js's `detectSupport`).
let _gltfSupport = null;
function _gltfImageSupport() {
    return _gltfSupport ??= (async () => {
        const probe = async (type, b64) => {
            if (typeof createImageBitmap !== 'function') return false;
            try {
                const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
                const bmp = await createImageBitmap(new Blob([bytes], { type }));
                const ok = bmp.height === 1;
                bmp.close?.();
                return ok;
            } catch (_) { return false; }
        };
        const [webp, avif] = await Promise.all([
            probe('image/webp', 'UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA'),
            probe('image/avif', 'AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAADybWV0YQAAAAAAAAAoaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAGxpYmF2aWYAAAAADnBpdG0AAAAAAAEAAAAeaWxvYwAAAABEAAABAAEAAAABAAABGgAAABcAAAAoaWluZgAAAAAAAQAAABppbmZlAgAAAAABAABhdjAxQ29sb3IAAAAAamlwcnAAAABLaXBjbwAAABRpc3BlAAAAAAAAAAEAAAABAAAAEHBpeGkAAAAAAwgICAAAAAxhdjFDgQAMAAAAABNjb2xybmNseAACAAIABoAAAAAXaXBtYQAAAAAAAAABAAEEAQKDBAAAAB9tZGF0EgAKCBgABogQEDQgMgkQAAAAB8dSLfI='),
        ]);
        return { webp, avif };
    })();
}

/// An image the Rust decoders do not take (JPEG, WebP, AVIF…), through the
/// browser's: RGBA rows top first, or null without one.
async function _gltfDecodeImage(bytes, mimeType) {
    if (typeof createImageBitmap !== 'function') return null;
    const bmp = await createImageBitmap(new Blob([bytes], { type: mimeType }),
        { premultiplyAlpha: 'none', colorSpaceConversion: 'none' });
    try {
        const { width, height } = bmp;
        const canvas = typeof OffscreenCanvas === 'function'
            ? new OffscreenCanvas(width, height)
            : Object.assign(document.createElement('canvas'), { width, height });
        const ctx = canvas.getContext('2d', { willReadFrequently: true });
        ctx.drawImage(bmp, 0, 0);
        const data = ctx.getImageData(0, 0, width, height).data;
        return { width, height, data: new Uint8Array(data.buffer, data.byteOffset, data.byteLength) };
    } finally {
        bmp.close?.();
    }
}

/// Fetch a resource the file names (relative to the resource path), with the
/// loader's manager, headers and credentials.
function _gltfFetch(options, uri) {
    return new Promise((resolve, reject) => {
        const fl = new FileLoader(options.manager);
        fl.setResponseType('arraybuffer');
        fl.setRequestHeader(options.requestHeader);
        fl.setWithCredentials(options.crossOrigin === 'use-credentials');
        fl.load(LoaderUtils.resolveURL(uri, options.path), resolve, undefined, reject);
    });
}

function _gltfWarn(p) {
    for (const w of p.takeWarnings()) console.warn(w); // glue: marshal
}

/// three.js's `parser`: `json`, `associations`, `options`, `extensions`,
/// `plugins`, and `getDependency` / `getDependencies` (with the `load*`
/// names), resolved from what the Rust parser made — or loaded from it, for
/// what no scene used.
class _GLTFParser {
    constructor(state, json, options) {
        this._state = state;
        this.json = json;
        this.options = options;
        this.extensions = {};
        this.plugins = {};
        this.associations = new Map();
        this.fileLoader = new FileLoader(options.manager).setResponseType('arraybuffer');
        this.textureLoader = new TextureLoader(options.manager);
    }
    setExtensions(extensions) { this.extensions = extensions; }
    setPlugins(plugins) { this.plugins = plugins; }
    getDependency(type, index) { return this._state.dependency(type, index); }
    getDependencies(type) {
        const defs = this.json[type === 'mesh' ? 'meshes' : `${type}s`] || [];
        return Promise.all(defs.map((_, i) => this.getDependency(type, i))); // glue: marshal
    }
    loadScene(i) { return this.getDependency('scene', i); }
    loadNode(i) { return this.getDependency('node', i); }
    loadMesh(i) { return this.getDependency('mesh', i); }
    loadMaterial(i) { return this.getDependency('material', i); }
    loadTexture(i) { return this.getDependency('texture', i); }
    loadCamera(i) { return this.getDependency('camera', i); }
    loadSkin(i) { return this.getDependency('skin', i); }
    loadAnimation(i) { return this.getDependency('animation', i); }
    loadAccessor(i) { return this.getDependency('accessor', i); }
    loadBufferView(i) { return this.getDependency('bufferView', i); }
    loadBuffer(i) { return this.getDependency('buffer', i); }
}

/// One load: the Rust parser, and the three.js objects wrapping what it made.
class _GLTFState {
    constructor(p, json, options) {
        this.p = p;
        this.graph = _hiddenGraph();
        this.options = options;
        this.parser = new _GLTFParser(this, json, options);
        this.objects = []; this.geometries = []; this.materials = []; this.textures = [];
        this.skeletons = []; this.clips = []; this.records = [];
        this.cache = new Map();
    }
    async fetchBuffers() {
        const p = this.p;
        await Promise.all(Array.from(p.externalBuffers(), async ([i, uri]) => {
            try {
                p.setBuffer(i, new Uint8Array(await _gltfFetch(this.options, uri)));
            } catch (_) {
                p.setBufferError(i, `THREE.GLTFLoader: Failed to load buffer "${uri}".`);
            }
        }));
    }
    /// Supply the images `next()` asks for until it asks for none.
    async fetchImages(next) {
        for (let round = 0; round < 8; round++) {
            const reqs = next();
            if (!reqs.length) return;
            await Promise.all(reqs.map((r) => this._image(r)));
        }
    }
    async _image(r) {
        const p = this.p;
        try {
            const bytes = r.bytes ?? new Uint8Array(await _gltfFetch(this.options, r.uri));
            if (p.setImageBytes(r.index, bytes)) return;
            const img = await _gltfDecodeImage(bytes, r.mimeType);
            if (img) p.setImageRgba(r.index, img.width, img.height, img.data);
            else p.setImageFailed(r.index, `no image decoder for ${r.mimeType}`);
        } catch (e) {
            console.error('THREE.GLTFLoader: Couldn\'t load texture', r.uri ?? `image ${r.index}`);
            p.setImageFailed(r.index, String(e?.message ?? e));
        }
    }
    /// `parser.getDependency`, cached per type and index as three.js caches it.
    dependency(type, index) {
        const key = type + ':' + index;
        let dep = this.cache.get(key);
        if (!dep) {
            dep = this._dependency(type, index);
            this.cache.set(key, dep);
        }
        return dep;
    }
    async _dependency(type, index) {
        const p = this.p;
        switch (type) {
            case 'accessor': {
                const a = p.accessor(index);
                return new BufferAttribute(a.array, a.itemSize);
            }
            case 'bufferView': return p.bufferView(index).buffer;
            case 'buffer': return p.buffer(index).buffer;
            case 'scene': case 'node': case 'mesh': case 'material': case 'texture':
            case 'camera': case 'skin': case 'animation': case 'light': {
                await this.fetchImages(() => p.pendingImagesFor(type, index));
                const d = p.load(this.graph.w, type, index);
                _gltfWarn(p);
                this.absorb(d);
                if (d.result < 0) return type === 'texture' ? null : undefined;
                const list = type === 'material' ? this.materials : type === 'texture' ? this.textures
                    : type === 'skin' ? this.skeletons : type === 'animation' ? this.clips : this.objects;
                return list[d.result];
            }
            default: {
                for (const plugin of Object.values(this.parser.plugins)) {
                    const dep = plugin.getDependency?.(type, index);
                    if (dep) return dep;
                }
                throw new Error('Unknown type: ' + type);
            }
        }
    }

    /// Wrap everything new in `d` (from `parse` or `load`).
    absorb(d) {
        d.records.forEach((r, i) => {
            const rec = this.records[i] ??= {};
            Object.assign(rec, r);
        });
        for (const t of d.textures) this.textures[t.index] = this._texture(t);
        for (const g of d.geometries) this.geometries[g.index] = this._geometry(g);
        for (const m of d.materials) this.materials[m.index] = this._material(m);
        const fresh = d.objects.map((o) => {
            const obj = this._object(o);
            this.objects[o.index] = obj;
            return [o, obj];
        });
        for (const [o, obj] of fresh) {
            if (o.lightTarget !== undefined) obj.target = this.objects[o.lightTarget];
        }
        for (const s of d.skeletons) {
            this.skeletons[s.index] = new Skeleton(
                s.bones.map((b) => this.objects[b]),
                s.bones.map((_, i) => new Matrix4().fromArray(s.inverses, i * 16)),
            );
        }
        for (const [o, obj] of fresh) {
            // `mesh.bind(skeleton, identity)`.
            if (o.skeleton !== undefined) obj.bind(this.skeletons[o.skeleton], new Matrix4());
        }
        d.children.forEach((kids, i) => {
            const parent = this.objects[i];
            if (!parent) return;
            for (const k of kids) {
                const c = this.objects[k];
                if (c && c.parent !== parent) parent.add(c);
            }
        });
        const assoc = this.parser.associations;
        const record = (a) => (a === -1 ? undefined : this.records[a]);
        for (const t of d.textures) if (t.association !== undefined) assoc.set(this.textures[t.index], record(t.association));
        for (const m of d.materials) if (m.association !== undefined) assoc.set(this.materials[m.index], record(m.association));
        for (const [o, obj] of fresh) {
            if (o.association !== undefined && o.association >= 0 && this.p.objectAssociated(o.index)) {
                assoc.set(obj, this.records[o.association]);
            }
        }
        this._adopt(fresh);
        for (const c of d.clips) this.clips[c.index] = this._clip(c);
    }

    _texture(t) {
        const tex = new Texture();
        tex._w = t.w;
        tex.isTexture = true;
        tex.uuid = MathUtils.generateUUID();
        tex.image = { width: t.width, height: t.height };
        tex.name = t.name;
        tex.flipY = false;
        tex.magFilter = t.magFilter; tex.minFilter = t.minFilter;
        tex.wrapS = t.wrapS; tex.wrapT = t.wrapT;
        tex.channel = t.channel;
        tex.offset = new Vector2(t.offset[0], t.offset[1]);
        tex.repeat = new Vector2(t.repeat[0], t.repeat[1]);
        tex.rotation = t.rotation;
        tex.center = new Vector2(0, 0);
        tex.colorSpace = t.srgb ? 'srgb' : '';
        tex.userData = t.userData;
        return tex;
    }

    _geometry(g) {
        const geo = new BufferGeometry();
        for (const a of g.attributes) geo.setAttribute(a.name, new BufferAttribute(a.array, a.itemSize));
        if (g.indices) geo.setIndex(g.indices);
        if (g.morphAttributes.length) {
            const morph = {};
            for (const e of g.morphAttributes) morph[e.name] = e.targets.map((t) => new BufferAttribute(t.array, t.itemSize));
            geo.morphAttributes = morph;
            geo.morphTargetsRelative = g.morphTargetsRelative;
        }
        geo.userData = g.userData;
        if (g.boxMin) {
            geo.boundingBox = new Box3(new Vector3(...g.boxMin), new Vector3(...g.boxMax));
            geo.boundingSphere = new Sphere(new Vector3(...g.sphereCenter), g.sphereRadius);
        }
        // The wasm geometry is the parser's — attributes, index and morph
        // targets as these arrays hold them — until an edit rebuilds it.
        geo._w = g.wBuffer;
        geo._geom = g.w;
        geo._geomVersion = geo._version;
        geo._geomRange = geo._rangeVersion;
        return geo;
    }

    _material(m) {
        const Ctor = { MeshStandardMaterial, MeshPhysicalMaterial, MeshBasicMaterial, PointsMaterial, LineBasicMaterial }[m.type];
        const P = m.params;
        const scalar = {};
        for (const k of ['roughness', 'metalness', 'clearcoat', 'clearcoatRoughness', 'opacity', 'transparent', 'side', 'alphaTest', 'depthWrite', 'depthTest']) {
            if (typeof P[k] === 'number' || typeof P[k] === 'boolean') scalar[k] = P[k];
        }
        const mat = new Ctor(scalar);
        // Parameters first, while the setters reach only the placeholder wasm
        // material the constructor made; then the parser's own material.
        const textures = [];
        for (const [k, v] of Object.entries(P)) {
            if (v && typeof v === 'object' && 'texture' in v) { textures.push([k, this.textures[v.texture]]); continue; }
            if (v && typeof v === 'object' && 'color' in v) {
                if (k === 'color' && typeof mat.color?.setRGB === 'function') mat.color.setRGB(...v.color);
                else mat[k] = new Color(...v.color);
                continue;
            }
            if (v && typeof v === 'object' && 'vec2' in v) { mat[k] = new Vector2(...v.vec2); continue; }
            if (Array.isArray(v)) { mat[k] = v.slice(); continue; }
            mat[k] = v;
        }
        const defaults = {
            ..._GLTF_BASE_DEFAULTS,
            ...(_GLTF_MATERIAL_DEFAULTS[m.type === 'MeshPhysicalMaterial' ? 'MeshStandardMaterial' : m.type] ?? {}),
            ...(m.type === 'MeshPhysicalMaterial' ? _GLTF_MATERIAL_DEFAULTS.MeshPhysicalMaterial : {}),
        };
        for (const [k, def] of Object.entries(defaults)) {
            if (!(k in P) && mat[k] === undefined) mat[k] = typeof def === 'function' ? def() : def;
        }
        if (!(mat.color instanceof Color)) mat.color = new Color(1, 1, 1);
        if (m.w) mat._w = m.w;
        for (const [k, tex] of textures) {
            // A map slot with a setter keeps its texture in `_<slot>`; set that,
            // so the wasm material keeps the texture view the parser chose.
            const d = Object.getOwnPropertyDescriptor(mat, k);
            if (d?.set && ('_' + k) in mat) mat['_' + k] = tex;
            else if (d?.set) Object.defineProperty(mat, k, { value: tex, writable: true, enumerable: true, configurable: true });
            else mat[k] = tex;
        }
        mat.name = m.name;
        mat.userData = m.userData;
        mat.type = m.type;
        mat['is' + m.type] = true;
        if (m.type === 'MeshPhysicalMaterial') mat.isMeshStandardMaterial = true;
        mat.isMaterial = true;
        mat.uuid ??= MathUtils.generateUUID();
        return mat;
    }

    _object(o) {
        const geo = o.geometry !== undefined ? this.geometries[o.geometry] : undefined;
        const mat = o.material !== undefined ? this.materials[o.material] : undefined;
        let obj;
        switch (o.type) {
            case 'Group': obj = new Group(); break;
            case 'Bone': obj = new Bone(); break;
            case 'Mesh': obj = new Mesh(geo, mat); break;
            case 'SkinnedMesh': obj = new SkinnedMesh(geo, mat); break;
            case 'InstancedMesh':
                obj = new InstancedMesh(geo, mat, o.count);
                obj.instanceMatrix.array.set(o.instanceMatrix);
                if (o.instanceColor) obj.instanceColor = new InstancedBufferAttribute(o.instanceColor, o.instanceColorSize);
                break;
            case 'Line': obj = new Line(geo, mat); break;
            case 'LineSegments': obj = new LineSegments(geo, mat); break;
            case 'LineLoop': obj = new LineLoop(geo, mat); break;
            case 'Points': obj = new Points(geo, mat); break;
            case 'PerspectiveCamera': obj = new PerspectiveCamera(...o.camera); break;
            case 'OrthographicCamera': obj = new OrthographicCamera(...o.camera); break;
            case 'DirectionalLight': obj = new DirectionalLight(); break;
            case 'PointLight': obj = new PointLight(); break;
            case 'SpotLight': obj = new SpotLight(); break;
            default: obj = new Object3D();
        }
        if (o.light) {
            const l = o.light;
            obj.color.setRGB(...l.color);
            obj.intensity = l.intensity;
            obj.decay = l.decay;
            if (o.type !== 'DirectionalLight') obj.distance = l.distance;
            if (o.type === 'SpotLight') { obj.angle = l.angle; obj.penumbra = l.penumbra; }
            if (o.w) obj._w = o.w;
        }
        obj.name = o.name;
        obj.userData = o.userData;
        if (o.position) {
            obj.position.set(...o.position);
            obj.quaternion.set(...o.quaternion);
            obj.scale.set(...o.scale);
        }
        if (o.morphTargetInfluences) {
            obj.morphTargetInfluences = o.morphTargetInfluences.slice();
            obj.morphTargetDictionary = { ...o.morphTargetDictionary };
        }
        return obj;
    }

    /// Give each new object the node the parser made for it (rather than a
    /// new one), and push its state as the mirror does for a node it creates.
    _adopt(fresh) {
        const graph = this.graph, w = graph.w;
        const adopted = [];
        for (const [o, obj] of fresh) {
            const handle = w.handleOf(o.id);
            if (!handle) continue;
            const kind = obj._mirrorKind();
            if (!w.nodeIsKind(handle, kind)) {
                // Not the node this object needs: let the mirror make that.
                console.warn(`THREE.GLTFLoader: node for ${o.type} "${o.name}" is a ${w.nodeInfo(handle)?.kind}; rebuilt`);
                w.deleteNode(handle);
                continue;
            }
            const rec = { graph, handle, id: handle.id, kind, parentId: undefined, childIds: null };
            obj._m = rec;
            graph.objects.set(rec.id, obj._wref ??= new WeakRef(obj));
            _nodeFinalizer?.register(obj, { graph, id: rec.id }, rec);
            _mirrorQueue.delete(obj);
            adopted.push(obj);
        }
        for (const obj of adopted) if (obj._m) _mirrorPush(obj, _D_ALL | obj._dirtyFlags);
    }

    _clip(c) {
        const tracks = c.tracks.map((t) => {
            const target = this.objects[t.target];
            const name = (target.name ? target.name : target.uuid) + '.' + t.property;
            const Track = t.kind === 'quaternion' ? QuaternionKeyframeTrack
                : t.kind === 'number' ? NumberKeyframeTrack : VectorKeyframeTrack;
            const track = new Track(name, t.times, t.values, _GLTF_INTERPOLATION[t.interpolation]);
            if (t.interpolation === 'CUBICSPLINE') {
                const quaternion = t.kind === 'quaternion';
                track.createInterpolant = function InterpolantFactoryMethodGLTFCubicSpline(result) {
                    const Interp = quaternion ? GLTFCubicSplineQuaternionInterpolant : GLTFCubicSplineInterpolant;
                    return new Interp(this.times, this.values, this.getValueSize() / 3, result);
                };
                track.createInterpolant.isInterpolantFactoryMethodGLTFCubicSpline = true;
            }
            return track;
        });
        return new AnimationClip(c.name, -1, tracks);
    }
}

/// `GLTFLoader.parse`, to the three.js result.
async function _gltfParse(loader, data, path) {
    const Binding = _optional.WebGltfParser;
    if (!Binding) throw new Error('THREE.GLTFLoader: this wasm build has no glTF parser (rebuild web/pkg)');
    let bytes;
    if (typeof data === 'string') bytes = new TextEncoder().encode(data);
    else if (data instanceof ArrayBuffer) bytes = new Uint8Array(data);
    else if (ArrayBuffer.isView(data)) bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    else bytes = new TextEncoder().encode(JSON.stringify(data));
    const p = new Binding(bytes);
    // Plain opaque PNGs to the browser's decoder (exact for them, native and
    // off the main thread); `_image` falls back to it when wasm declines.
    if (typeof createImageBitmap === 'function') p.setCallerDecodesOpaquePng?.(true);
    const isObject = data && typeof data === 'object' && !(data instanceof ArrayBuffer) && !ArrayBuffer.isView(data);
    const json = isObject ? data : JSON.parse(p.jsonText());
    const options = {
        path: path || loader.resourcePath || '',
        crossOrigin: loader.crossOrigin,
        requestHeader: loader.requestHeader,
        manager: loader.manager,
        ktx2Loader: loader.ktx2Loader,
        meshoptDecoder: loader.meshoptDecoder,
    };
    const state = new _GLTFState(p, json, options);
    const parser = state.parser;
    const extensions = {};
    for (const name of _GLTF_PLUGIN_NAMES) extensions[name] = true;
    for (const name of json.extensionsUsed || []) if (_GLTF_USED_EXTENSIONS.includes(name)) extensions[name] = { name };
    const plugins = {};
    for (const callback of loader.pluginCallbacks) {
        const plugin = callback(parser);
        if (!plugin.name) console.error('THREE.GLTFLoader: Invalid plugin found: missing name');
        plugins[plugin.name] = plugin;
        extensions[plugin.name] = true;
        for (const hook of ['loadMesh', 'loadNode', 'loadMaterial', 'loadTexture', 'loadBufferView', 'loadAnimation',
            'createNodeMesh', 'createNodeAttachment', 'getMaterialType', 'extendMaterialParams']) {
            if (typeof plugin[hook] === 'function') {
                console.warn(`THREE.GLTFLoader: plugin "${plugin.name}" implements ${hook}, which this loader does not call (only beforeRoot, afterRoot and getDependency are).`);
            }
        }
    }
    parser.setExtensions(extensions);
    parser.setPlugins(plugins);
    _gltfWarn(p);
    const used = json.extensionsUsed || [];
    if (used.includes('EXT_texture_webp') || used.includes('EXT_texture_avif')) {
        const support = await _gltfImageSupport();
        p.setImageSupport(support.webp, support.avif);
    }
    await state.fetchBuffers();
    await Promise.all(Object.values(plugins).map((pl) => pl.beforeRoot?.()));
    await state.fetchImages(() => p.pendingImages());
    const d = p.parse(state.graph.w);
    _gltfWarn(p);
    state.absorb(d);
    // What `getDependency` would load now resolves to what `parse` made.
    d.scenes.forEach((s, i) => s >= 0 && state.cache.set('scene:' + i, Promise.resolve(state.objects[s])));
    d.animations.forEach((a, i) => a >= 0 && state.cache.set('animation:' + i, Promise.resolve(state.clips[a])));
    const result = {
        scene: d.scene === undefined ? undefined : state.objects[d.scene],
        scenes: d.scenes.map((s) => state.objects[s]),
        animations: d.animations.map((a) => state.clips[a]),
        cameras: d.cameras.map((c) => (c < 0 ? undefined : state.objects[c])),
        asset: json.asset,
        parser,
        userData: d.userData,
    };
    await Promise.all(Object.values(plugins).map((pl) => pl.afterRoot?.(result)));
    for (const scene of result.scenes) scene.updateMatrixWorld();
    return result;
}

/// three.js r165 `GLTFLoader`: `load` / `loadAsync` / `parse` / `parseAsync`,
/// the resource path and request options, and the decoder setters (accepted;
/// Draco, meshopt and KTX2 are decoded in Rust whichever is set).
export class GLTFLoader extends _Loader {
    constructor(manager) {
        super(manager);
        this.dracoLoader = null;
        this.ktx2Loader = null;
        this.meshoptDecoder = null;
        this.pluginCallbacks = [];
    }
    load(url, onLoad, onProgress, onError) {
        const resourcePath = shimGltfResourcePath(this.resourcePath ?? '', this.path ?? '', url);
        this.manager.itemStart(url);
        const _onError = (e) => {
            if (onError) onError(e); else console.error(e);
            this.manager.itemError(url);
            this.manager.itemEnd(url);
        };
        const loader = new FileLoader(this.manager);
        loader.setPath(this.path);
        loader.setResponseType('arraybuffer');
        loader.setRequestHeader(this.requestHeader);
        loader.setWithCredentials(this.withCredentials);
        loader.load(url, (data) => {
            this.parse(data, resourcePath, (gltf) => {
                onLoad(gltf);
                this.manager.itemEnd(url);
            }, _onError);
        }, onProgress, _onError);
    }
    setDRACOLoader(dracoLoader) { this.dracoLoader = dracoLoader; return this; }
    setDDSLoader() {
        throw new Error('THREE.GLTFLoader: "MSFT_texture_dds" no longer supported. Please update to "KHR_texture_basisu".');
    }
    setKTX2Loader(ktx2Loader) { this.ktx2Loader = ktx2Loader; return this; }
    setMeshoptDecoder(meshoptDecoder) { this.meshoptDecoder = meshoptDecoder; return this; }
    register(callback) {
        if (this.pluginCallbacks.indexOf(callback) === -1) this.pluginCallbacks.push(callback);
        return this;
    }
    unregister(callback) {
        const i = this.pluginCallbacks.indexOf(callback);
        if (i !== -1) this.pluginCallbacks.splice(i, 1);
        return this;
    }
    parse(data, path, onLoad, onError) {
        // As three.js's: an error thrown by `onLoad` reaches `onError` too.
        _untilPanic(_gltfParse(this, data, path))
            .then((gltf) => onLoad(gltf))
            .catch((e) => { if (onError) onError(e); else console.error(e); });
    }
    parseAsync(data, path) {
        return new Promise((resolve, reject) => this.parse(data, path, resolve, reject));
    }
}
/**
 * Alembic (`.abc`) geometry caches.
 *
 * The Rust side reads the Ogawa container and the `PolyMesh` geometry in it.
 * `parse` gives the first mesh; `meshNames` says what else is in there, because
 * a cache usually holds a scene rather than a model.
 */
export class AlembicLoader extends _Loader {
    constructor(manager) { super(manager); this._w = new WebAlembicLoader(); }
    load(url, onLoad, _onProgress, onError) {
        new FileLoader(this.manager).load(url, (buf) => {
            try {
                const u8 = buf instanceof ArrayBuffer ? new Uint8Array(buf) : buf;
                const group = new Group();
                group.add(new Mesh(_wrapLoaderGeometry(this._w.parse(u8)), new MeshStandardMaterial()));
                onLoad?.(group);
            } catch (e) { onError?.(e); }
        }, undefined, onError);
    }
    parse(buffer) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : buffer;
        return _wrapLoaderGeometry(this._w.parse(u8));
    }
    /** The names of every PolyMesh in the archive. */
    meshNames(buffer) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : buffer;
        return this._w.mesh_names(u8);
    }
}

/**
 * USD — `.usda`, `.usdc` and `.usdz`.
 *
 * Available only when the wasm bundle was built with the `usd` feature, which
 * is why the binding is looked up rather than imported: a build without it
 * should fail with a clear message here, not at import time for everyone.
 */
export class USDLoader extends _Loader {
    constructor(manager) {
        super(manager);
        const Binding = _optional.WebUsdLoader;
        if (!Binding) {
            throw new Error('USDLoader: this build has no USD support (rebuild with --features usd)');
        }
        this._w = new Binding();
    }
    load(url, onLoad, _onProgress, onError) {
        new FileLoader(this.manager).load(url, (buf) => {
            try {
                const u8 = buf instanceof ArrayBuffer ? new Uint8Array(buf) : buf;
                const group = new Group();
                group.add(new Mesh(_wrapLoaderGeometry(this._w.parse(u8)), new MeshStandardMaterial()));
                onLoad?.(group);
            } catch (e) { onError?.(e); }
        }, undefined, onError);
    }
    parse(buffer) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : buffer;
        return _wrapLoaderGeometry(this._w.parse(u8));
    }
    /** Which of the three forms the bytes are — USD has no useful extension. */
    sniff(buffer) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : buffer;
        return this._w.sniff(u8);
    }
}

export class FBXLoader extends _Loader {
    constructor(manager) { super(manager); this._w = new WebFbxLoader(); }
    load(url, onLoad, _onProgress, onError) {
        new FileLoader(this.manager).load(url, (buf) => {
            try {
                const u8 = buf instanceof ArrayBuffer ? new Uint8Array(buf) : buf;
                const geom = this._w.parse(u8);
                const group = new Group();
                group.add(new Mesh(_wrapLoaderGeometry(geom), new MeshStandardMaterial()));
                onLoad?.(group);
            } catch (e) { onError?.(e); }
        }, undefined, onError);
    }
    parse(buffer) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : buffer;
        const geom = this._w.parse(u8);
        return _wrapLoaderGeometry(geom);
    }
}
export class ColladaLoader extends _Loader {
    constructor(manager) { super(manager); this._w = new WebColladaLoader(); }
    load(url, onLoad, _onProgress, onError) {
        new FileLoader(this.manager).load(url, (text) => {
            try {
                const geom = this._w.parse(text);
                const scene = new Scene();
                scene.add(new Mesh(_wrapLoaderGeometry(geom), new MeshStandardMaterial()));
                onLoad?.({ scene });
            } catch (e) { onError?.(e); }
        }, undefined, onError);
    }
    parse(text) {
        const geom = this._w.parse(text);
        const scene = new Scene();
        scene.add(new Mesh(_wrapLoaderGeometry(geom), new MeshStandardMaterial()));
        return { scene };
    }
}
export class EXRLoader extends _Loader {
    constructor(manager) { super(manager); this._w = new WebExrLoader(); }
    load(url, onLoad, _onProgress, onError) {
        new FileLoader(this.manager).load(url, (buf) => {
            try {
                const u8 = buf instanceof ArrayBuffer ? new Uint8Array(buf) : buf;
                onLoad?.(_wrapWebTexture(this._w.parse(u8)));
            } catch (e) { onError?.(e); }
        }, undefined, onError);
    }
    parse(buffer) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : buffer;
        return _wrapWebTexture(this._w.parse(u8));
    }
}

// KTX2Loader — the container, zlib supercompression, BGRA and BC1/BC7 blocks
// read by `WebKtx2Loader` (src/loaders/ktx2.rs); Basis Universal and zstd
// payloads are refused by name, as there is no transcoder here.
export class KTX2Loader extends _Loader {
    constructor(manager) {
        super(manager);
        this._w = new WebKtx2Loader();
        this.transcoderPath = '';
    }
    setTranscoderPath(path) { this.transcoderPath = path; return this; }
    setWorkerLimit() { return this; }
    detectSupport() { return this; }
    dispose() { return this; }
    _parse(buffer) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : buffer;
        const texture = _wrapWebTexture(this._w.parseTexture(u8));
        texture.flipY = false;
        texture.generateMipmaps = false;
        texture.needsUpdate = true;
        return texture;
    }
    load(url, onLoad, onProgress, onError) {
        new FileLoader(this.manager).load(url, (buf) => {
            try { onLoad?.(this._parse(buf)); } catch (e) { if (onError) onError(e); else throw e; }
        }, onProgress, onError);
    }
    parse(buffer, onLoad, onError) {
        try {
            const texture = this._parse(buffer);
            onLoad?.(texture);
            return texture;
        } catch (e) {
            if (onError) onError(e); else throw e;
        }
    }
}

// DRACOLoader — `.drc` meshes decoded by the crate's Draco decoder
// (src/loaders/draco/), not Google's: `WebDracoLoader.decode` returns what
// three.js's DRACOLoader builds (position / normal / color / uv + index).
export class DRACOLoader extends _Loader {
    constructor(manager) {
        super(manager);
        this._w = new WebDracoLoader();
        this.decoderPath = '';
        this.decoderConfig = {};
        this.workerLimit = 4;
    }
    setDecoderPath(path) { this.decoderPath = path; return this; }
    setDecoderConfig(config) { this.decoderConfig = config; return this; }
    setWorkerLimit(workerLimit) { this.workerLimit = workerLimit; return this; }
    preload() { return this; }
    dispose() { return this; }
    _decode(buffer, srgbColors) {
        const u8 = buffer instanceof ArrayBuffer ? new Uint8Array(buffer) : new Uint8Array(buffer.buffer ?? buffer, buffer.byteOffset ?? 0, buffer.byteLength);
        return _fillFromWasm(new BufferGeometry(), this._w.decode(u8, srgbColors));
    }
    /// three.js: `parse` decodes vertex colours as sRGB.
    parse(buffer, onLoad, onError = () => {}) {
        try { onLoad?.(this._decode(buffer, true)); } catch (e) { onError(e); }
    }
    /// three.js: linear vertex colours unless `vertexColorSpace` is sRGB.
    decodeDracoFile(buffer, callback, _attributeIDs, _attributeTypes, vertexColorSpace = 'srgb-linear', onError = () => {}) {
        return Promise.resolve()
            .then(() => {
                const geometry = this._decode(buffer, vertexColorSpace === 'srgb');
                callback?.(geometry);
                return geometry;
            })
            .catch(onError);
    }
    load(url, onLoad, onProgress, onError) {
        new FileLoader(this.manager).load(url, (buf) => this.parse(buf, onLoad, onError), onProgress, onError);
    }
}

// ---- Pass 7: more controls + post-fx + WebGLRenderer extras ----
function _noopControls(type) {
    return { _w: null, type, enabled: true, update() {}, dispose() {}, addEventListener(){}, removeEventListener(){}, dispatchEvent(){} };
}

// DragControls — three.js r165's, over `controls/drag.rs`: the cast is the
// shim's Raycaster (objects' own `raycast` included, as in three.js), the
// drag itself — the plane facing the camera through the picked object, the
// parent's transform divided out, `transformGroup`, rotate mode — runs in
// Rust on the scene node, which the object then reads back. Dispatches
// `hoveron` / `hoveroff` / `dragstart` / `drag` / `dragend` and sets the
// cursor as three.js does.
export class DragControls extends EventDispatcher {
    constructor(objects = [], camera, domElement) {
        super();
        this._objects = objects;
        this._camera = camera;
        this._dom = domElement ?? null;
        this._w = new _optional.WebDragControls();
        this._raycaster = new Raycaster();
        this._pointer = new Vector2();
        this._graph = null;
        this.recursive = true;
        if (this._dom?.style) this._dom.style.touchAction = 'none';
        this._onMove = (e) => this._pointerMove(e);
        this._onDown = (e) => this._pointerDown(e);
        this._onCancel = () => this._pointerCancel();
        this.activate();
    }
    get enabled() { return this._w.enabled; }
    set enabled(v) { this._w.enabled = !!v; }
    get transformGroup() { return this._w.transformGroup; }
    set transformGroup(v) { this._w.transformGroup = !!v; }
    get mode() { return this._w.mode; }
    set mode(v) { this._w.mode = String(v); }
    get rotateSpeed() { return this._w.rotateSpeed; }
    set rotateSpeed(v) { this._w.rotateSpeed = Number(v); }
    get objects() { return this._objects; }
    activate() {
        const d = this._dom;
        if (!d?.addEventListener) return;
        d.addEventListener('pointermove', this._onMove);
        d.addEventListener('pointerdown', this._onDown);
        d.addEventListener('pointerup', this._onCancel);
        d.addEventListener('pointerleave', this._onCancel);
    }
    deactivate() {
        const d = this._dom;
        if (!d?.removeEventListener) return;
        d.removeEventListener('pointermove', this._onMove);
        d.removeEventListener('pointerdown', this._onDown);
        d.removeEventListener('pointerup', this._onCancel);
        d.removeEventListener('pointerleave', this._onCancel);
        if (d.style) d.style.cursor = '';
    }
    dispose() { this.deactivate(); }
    getObjects() { return this._objects; }
    setObjects(objects) { this._objects = objects; }
    getRaycaster() { return this._raycaster; }
    _updatePointer(event) {
        const rect = this._dom.getBoundingClientRect();
        this._pointer.fromArray(_optional.shimControlPointerNdc(event.clientX, event.clientY,
            rect.left, rect.top, rect.width, rect.height));
    }
    /// The nearest hit among the draggables, three.js's cast.
    _pick() {
        const hits = this._raycaster.intersectObjects(this._objects, this.recursive, []);
        return hits.length ? hits[0].object : null;
    }
    _cameraArgs() {
        const c = this._camera;
        c.updateWorldMatrix(true, false);
        const q = c.quaternion;
        return [Float32Array.from(c.matrixWorld.elements), Float32Array.from([q.x, q.y, q.z, q.w])];
    }
    /// Rust's events and cursor, onto the objects: a dragged object takes the
    /// pose Rust read off its node, then each event is dispatched.
    _apply(outcome, graph) {
        for (const ev of outcome.events) { // glue: marshal
            const object = graph.objectOf(ev.objectId);
            this._applyPose(object, ev.pose);
            this.dispatchEvent({ type: ev.type, object });
        }
        if (outcome.cursor !== undefined && this._dom?.style) this._dom.style.cursor = outcome.cursor;
    }
    _applyPose(object, pose) {
        if (pose && object?._m) object[pose.field].fromArray(pose.value);
    }
    _pointerDown(event) {
        if (this.enabled === false) return;
        this._updatePointer(event);
        this._raycaster.setFromCamera(this._pointer, this._camera);
        const hit = this._pick();
        const graph = hit?._m?.graph ?? this._graph ?? _hiddenGraph();
        this._graph = graph;
        const [cw, cq] = this._cameraArgs();
        this._apply(this._w.pointerDown(graph.w, this._pointer.x, this._pointer.y, this._raycaster._w,
            hit?._m?.id, cw, cq), graph);
    }
    _pointerMove(event) {
        if (this.enabled === false) return;
        this._updatePointer(event);
        this._raycaster.setFromCamera(this._pointer, this._camera);
        let graph = this._graph ?? _hiddenGraph();
        let hover = false, hitId;
        const selected = this._w.selected;
        if (selected === undefined) {
            if (event.pointerType === 'mouse' || event.pointerType === 'pen') {
                hover = true;
                const hit = this._pick();
                if (hit?._m) { graph = hit._m.graph; hitId = hit._m.id; }
            }
        } else {
            // The dragged node as the scene has it now.
            const obj = graph.objectOf(selected);
            if (obj) _mirrorSync(obj);
        }
        this._graph = graph;
        const [cw, cq] = this._cameraArgs();
        this._apply(this._w.pointerMove(graph.w, this._pointer.x, this._pointer.y, this._raycaster._w,
            hover, hitId, cw, cq), graph);
    }
    _pointerCancel() {
        if (this.enabled === false) return;
        this._apply(this._w.pointerCancel(), this._graph ?? _hiddenGraph());
    }
    update() {}
}

// FlyControls — three.js r165 (examples/jsm/controls/FlyControls.js) over
// `controls/fly.rs`: the move state, the movement / rotation vectors and
// `update(delta)`'s translate-and-turn run in Rust; this class forwards the
// DOM events (keys on `window`, the pointer on the element) and applies the
// pose to the object.
export class FlyControls extends EventDispatcher {
    constructor(object, domElement) {
        super();
        this.object = object;
        this.domElement = domElement;
        this._w = new _optional.WebFlyControls();
        this.tmpQuaternion = new Quaternion();
        this.moveVector = new Vector3();
        this.rotationVector = new Vector3();
        // `moveState` reads and writes through to Rust, so code that sets
        // `moveState.forward = 1` and calls `updateMovementVector()` works.
        const state = {};
        for (const [i, key] of _optional.WebFlyControls.moveStateKeys().entries()) { // glue: marshal
            Object.defineProperty(state, key, {
                enumerable: true,
                get: () => this._w.moveState()[i],
                set: (v) => { const s = this._w.moveState(); s[i] = Number(v) || 0; this._w.setMoveState(s); },
            });
        }
        this.moveState = state;
        this.keydown = (event) => { this._w.keyDown(event.code, !!event.altKey); this._readVectors(); };
        this.keyup = (event) => { this._w.keyUp(event.code); this._readVectors(); };
        this.pointerdown = (event) => { this._w.pointerDown(event.button); this._readVectors(); };
        this.pointermove = (event) => {
            const c = this.getContainerDimensions();
            this._w.pointerMove(event.pageX, event.pageY, c.size[0], c.size[1], c.offset[0], c.offset[1]);
            this._readVectors();
        };
        this.pointerup = (event) => { this._w.pointerUp(event.button); this._readVectors(); };
        this.pointercancel = () => { this._w.pointerCancel(); this._readVectors(); };
        this.contextMenu = (event) => { if (this.enabled === false) return; event.preventDefault(); };
        const d = domElement;
        if (d?.addEventListener) {
            d.addEventListener('contextmenu', this.contextMenu);
            d.addEventListener('pointerdown', this.pointerdown);
            d.addEventListener('pointermove', this.pointermove);
            d.addEventListener('pointerup', this.pointerup);
            d.addEventListener('pointercancel', this.pointercancel);
            if (typeof window !== 'undefined') {
                window.addEventListener('keydown', this.keydown);
                window.addEventListener('keyup', this.keyup);
            }
        }
        this._readVectors();
    }
    get enabled() { return this._w.enabled; }
    set enabled(v) { this._w.enabled = !!v; }
    get movementSpeed() { return this._w.movementSpeed; }
    set movementSpeed(v) { this._w.movementSpeed = Number(v); }
    get rollSpeed() { return this._w.rollSpeed; }
    set rollSpeed(v) { this._w.rollSpeed = Number(v); }
    get dragToLook() { return this._w.dragToLook; }
    set dragToLook(v) { this._w.dragToLook = !!v; }
    get autoForward() { return this._w.autoForward; }
    set autoForward(v) { this._w.autoForward = !!v; }
    get movementSpeedMultiplier() { return this._w.movementSpeedMultiplier; }
    get status() { return this._w.status; }
    _readVectors() {
        const v = this._w.vectors();
        this.moveVector.set(v[0], v[1], v[2]);
        this.rotationVector.set(v[3], v[4], v[5]);
    }
    updateMovementVector() { this._w.updateMovementVector(); this._readVectors(); }
    updateRotationVector() { this._w.updateRotationVector(); this._readVectors(); }
    getContainerDimensions() {
        if (typeof document === 'undefined' || this.domElement != document) {
            return {
                size: [this.domElement.offsetWidth, this.domElement.offsetHeight],
                offset: [this.domElement.offsetLeft, this.domElement.offsetTop],
            };
        }
        return { size: [window.innerWidth, window.innerHeight], offset: [0, 0] };
    }
    update(delta) {
        const o = this.object;
        if (!o) return;
        const p = o.position, q = o.quaternion;
        const r = this._w.update(delta, Float64Array.of(p.x, p.y, p.z, q.x, q.y, q.z, q.w));
        if (!r) return;
        p.set(r[0], r[1], r[2]);
        q.set(r[3], r[4], r[5], r[6]);
        if (r[7]) this.dispatchEvent({ type: 'change' });
    }
    dispose() {
        const d = this.domElement;
        if (d?.removeEventListener) {
            d.removeEventListener('contextmenu', this.contextMenu);
            d.removeEventListener('pointerdown', this.pointerdown);
            d.removeEventListener('pointermove', this.pointermove);
            d.removeEventListener('pointerup', this.pointerup);
            d.removeEventListener('pointercancel', this.pointercancel);
        }
        if (typeof window !== 'undefined') {
            window.removeEventListener('keydown', this.keydown);
            window.removeEventListener('keyup', this.keyup);
        }
    }
}

// The actions the controls' `mouseButtons` map buttons to, by three.js's
// numbers. Internal: threers' API has no `MOUSE`.
const _MOUSE = { LEFT: 0, MIDDLE: 1, RIGHT: 2, ROTATE: 0, DOLLY: 1, PAN: 2 };
// three.js's `TOUCH` (the controls' `touches`).
export const TOUCH = { ROTATE: 0, PAN: 1, DOLLY_PAN: 2, DOLLY_ROTATE: 3 };

// MapControls — three.js r165: OrbitControls with the left button panning,
// the right rotating, and panning over the plane orthogonal to the camera's
// up (`screenSpacePanning = false`), all in the Rust orbit controls.
export class MapControls extends OrbitControls {
    constructor(object, domElement) {
        super(object, domElement);
        this.screenSpacePanning = false;
        this.mouseButtons = { LEFT: _MOUSE.PAN, MIDDLE: _MOUSE.DOLLY, RIGHT: _MOUSE.ROTATE };
        this.touches = { ONE: TOUCH.PAN, TWO: TOUCH.DOLLY_ROTATE };
    }
}

// ArcballControls is a full-featured UI in three.js (gizmos, arcs); this
// provides working camera-orbit behaviour so user code that calls .update()
// doesn't crash.
export class ArcballControls {
    constructor(camera, domElement) {
        this._w = camera?._w ? new WebArcballControls(camera._w) : null;
        this.camera = camera || null;
        this.domElement = domElement || (typeof document !== 'undefined' ? document.body : null);
        this.enabled = true;
        this.target = new Vector3();
        this._ndc = new Vector2();
        Object.assign(this, EventDispatcherMixin);
        if (this.domElement?.addEventListener) {
            this._onDown = (e) => this._updateNdc(_CONTROL_INPUT.DOWN, e);
            this._onMove = (e) => this._updateNdc(_CONTROL_INPUT.MOVE, e);
            this._onUp = (e) => this._updateNdc(_CONTROL_INPUT.UP, e);
            this._onWheel = (e) => this._updateNdc(_CONTROL_INPUT.WHEEL, e);
            this.domElement.addEventListener('pointerdown', this._onDown);
            this.domElement.addEventListener('pointermove', this._onMove);
            this.domElement.addEventListener('pointerup', this._onUp);
            this.domElement.addEventListener('wheel', this._onWheel);
        }
    }
    /// One pointer / wheel event into wasm (`ArcballInput`): the rotating
    /// state, the pointer's NDC over the element and the camera update.
    _updateNdc(kind, e) {
        if (!this._w || !this.camera?._w) return;
        const rect = this.domElement.getBoundingClientRect?.();
        if (rect) this._w.setRect(rect.left, rect.top, rect.width, rect.height);
        this._w.setTarget(this.target.x, this.target.y, this.target.z);
        const applied = this._w.input(this.camera._w, kind, e.clientX ?? 0, e.clientY ?? 0, e.button ?? 0,
            _controlModifiers(e), e.deltaY ?? 0, e.pointerId ?? 0, this.enabled);
        const n = this._w.ndc();
        this._ndc.set(n[0], n[1]);
        if (applied) _cameraFromWasm(this.camera);
    }
    update() {}
    dispose() {
        if (this.domElement?.removeEventListener) {
            this.domElement.removeEventListener('pointerdown', this._onDown);
            this.domElement.removeEventListener('pointermove', this._onMove);
            this.domElement.removeEventListener('pointerup', this._onUp);
            this.domElement.removeEventListener('wheel', this._onWheel);
        }
    }
    reset() { this.target.set(0, 0, 0); }
}
// TransformControls — three.js r165 (examples/jsm/controls/TransformControls.js)
// over `controls/transform` (Rust): the gizmo's handles (geometry baked as
// three.js's `setupGizmo` bakes it, its shared materials), their placement,
// hiding and highlighting each `updateMatrixWorld`, the drag plane, and the
// translate / rotate / scale math run there in f64. This class is the DOM and
// scene glue: it is the Object3D (with `_gizmo` and `_plane` children) the
// app adds to its scene, it casts at the pickers with the (Rust) Raycaster,
// hands the object's and camera's matrices over, and applies the poses and
// dispatches the events that come back in three.js's order.
class TransformControlsGizmo extends Object3D {
    constructor() {
        super();
        this.isTransformControlsGizmo = true;
        this.type = 'TransformControlsGizmo';
        this.gizmo = {};
        this.picker = {};
        this.helper = {};
    }
}
class TransformControlsPlane extends Mesh {
    constructor(geometry) {
        super(geometry, new MeshBasicMaterial({
            visible: false, wireframe: true, side: DoubleSide, transparent: true, opacity: 0.1, toneMapped: false,
        }));
        this.isTransformControlsPlane = true;
        this.type = 'TransformControlsPlane';
    }
}
/// A Rust-made geometry (`{ position, normal?, uv?, index? }`) as a BufferGeometry.
function _tcGeometry(g) {
    const geo = new BufferGeometry();
    geo.setAttribute('position', new BufferAttribute(g.position, 3));
    if (g.normal) geo.setAttribute('normal', new BufferAttribute(g.normal, 3));
    if (g.uv) geo.setAttribute('uv', new BufferAttribute(g.uv, 2));
    if (g.index) geo.setIndex(new BufferAttribute(g.index, 1));
    return geo;
}
const _tcRustProps = ['enabled', 'axis', 'mode', 'translationSnap', 'rotationSnap', 'scaleSnap',
    'space', 'size', 'dragging', 'showX', 'showY', 'showZ', 'rotationAngle'];
const _tcMatrix = new Matrix4();
// How each of Rust's events (`src/wasm/controls.rs` `events_to_js`) reaches
// the control: a property change, a pose field of the attached object, or
// an event to dispatch.
const _tcEmit = {
    prop(tc, e) { tc._emitProp(e.name, e.value); },
    pose(tc, e) { tc._object?.[e.field].fromArray(e.value); },
    event(tc, e) { tc.dispatchEvent(e.event); },
};
export class TransformControls extends Object3D {
    constructor(camera, domElement) {
        super();
        if (domElement === undefined) {
            console.warn('THREE.TransformControls: The second parameter "domElement" is now mandatory.');
            domElement = typeof document !== 'undefined' ? document : null;
        }
        this.isTransformControls = true;
        this.visible = false;
        this.domElement = domElement;
        if (domElement?.style) domElement.style.touchAction = 'none';
        const W = _optional.WebTransformControls;
        this._w = new W();
        this._camera = camera;
        this._object = undefined;
        this._raycaster = new Raycaster();

        // The gizmo: materials shared as three.js shares them, handles in the
        // order `setupGizmo` adds them, groups in the order they are created.
        const materials = [];
        for (let i = 0, n = W.materialCount(); i < n; i++) { // glue: marshal
            const d = W.materialInfo(i);
            const params = { depthTest: false, depthWrite: false, fog: false, toneMapped: false, transparent: true,
                color: d.color, opacity: d.opacity };
            materials.push(d.line ? new LineBasicMaterial(params) : new MeshBasicMaterial(params));
        }
        this._materials = materials;
        const gizmo = new TransformControlsGizmo();
        this._groups = [];
        for (const g of this._w.gizmoGroups()) { // glue: marshal
            const group = new Object3D();
            group.visible = g.visible;
            gizmo[g.group][g.mode] = group;
            gizmo.add(group);
            this._groups.push(group);
        }
        this._handles = [];
        for (let i = 0, n = this._w.handleCount(); i < n; i++) { // glue: marshal
            const info = this._w.handleInfo(i);
            const geometry = _tcGeometry(this._w.handleGeometry(i));
            const object = info.line ? new Line(geometry, materials[info.material]) : new Mesh(geometry, materials[info.material]);
            object.name = info.name;
            object.tag = info.tag;
            object.renderOrder = Infinity;
            this._groups[info.groupIndex].add(object);
            this._handles.push(object);
        }
        this._gizmo = gizmo;
        this.add(gizmo);
        this._plane = new TransformControlsPlane(_tcGeometry(W.planeGeometry()));
        this.add(this._plane);

        // three.js's public working vectors, refreshed from Rust.
        this.worldPosition = new Vector3();
        this.worldPositionStart = new Vector3();
        this.worldQuaternion = new Quaternion();
        this.worldQuaternionStart = new Quaternion();
        this.cameraPosition = new Vector3();
        this.cameraQuaternion = new Quaternion();
        this.pointStart = new Vector3();
        this.pointEnd = new Vector3();
        this.rotationAxis = new Vector3();
        this.eye = new Vector3();

        this._getPointer = (event) => {
            if (this.domElement?.ownerDocument?.pointerLockElement) return { x: 0, y: 0, button: event.button };
            const rect = this.domElement.getBoundingClientRect();
            const p = _optional.shimControlPointerNdc(event.clientX, event.clientY, rect.left, rect.top, rect.width, rect.height);
            return { x: p[0], y: p[1], button: event.button };
        };
        this._onPointerHover = (event) => {
            if (!this.enabled) return;
            if (event.pointerType === 'mouse' || event.pointerType === 'pen') this.pointerHover(this._getPointer(event));
        };
        this._onPointerDown = (event) => {
            if (!this.enabled) return;
            if (!(typeof document !== 'undefined' && document.pointerLockElement)) this.domElement.setPointerCapture?.(event.pointerId);
            this.domElement.addEventListener('pointermove', this._onPointerMove);
            this.pointerHover(this._getPointer(event));
            this.pointerDown(this._getPointer(event));
        };
        this._onPointerMove = (event) => {
            if (!this.enabled) return;
            this.pointerMove(this._getPointer(event));
        };
        this._onPointerUp = (event) => {
            if (!this.enabled) return;
            this.domElement.releasePointerCapture?.(event.pointerId);
            this.domElement.removeEventListener('pointermove', this._onPointerMove);
            this.pointerUp(this._getPointer(event));
        };
        if (domElement?.addEventListener) {
            domElement.addEventListener('pointerdown', this._onPointerDown);
            domElement.addEventListener('pointermove', this._onPointerHover);
            domElement.addEventListener('pointerup', this._onPointerUp);
        }
    }

    get camera() { return this._camera; }
    set camera(v) {
        if (this._camera === v) return;
        this._camera = v;
        this._emitProp('camera', v);
    }
    get object() { return this._object; }
    set object(v) {
        if (this._object === v) return;
        this._object = v;
        this._w?.setHasObject(v !== undefined && v !== null);
        this._emitProp('object', v);
    }

    /// Dispatch `<name>-changed` then `change`, as three.js's setters do.
    _emitProp(name, value) {
        this.dispatchEvent({ type: `${name}-changed`, value });
        this.dispatchEvent({ type: 'change' });
    }
    /// Rust's events, in order: property changes, the object's new pose, the
    /// control's own events (`kind` says which, see `_tcEmit`).
    _emit(events) {
        for (const e of events) _tcEmit[e.kind](this, e); // glue: marshal
        this._readWorld();
    }
    _readWorld() {
        const s = this._w.worldState();
        this.worldPosition.set(s[0], s[1], s[2]);
        this.worldPositionStart.set(s[3], s[4], s[5]);
        this.worldQuaternion.set(s[6], s[7], s[8], s[9]);
        this.worldQuaternionStart.set(s[10], s[11], s[12], s[13]);
        this.cameraPosition.set(s[14], s[15], s[16]);
        this.cameraQuaternion.set(s[17], s[18], s[19], s[20]);
        this.pointStart.set(s[21], s[22], s[23]);
        this.pointEnd.set(s[24], s[25], s[26]);
        this.rotationAxis.set(s[27], s[28], s[29]);
        this.eye.set(s[30], s[31], s[32]);
    }
    /// `[position, quaternion, scale, matrixWorld, hasParent, parent.matrixWorld]`.
    _objectState() {
        const o = this._object;
        if (o === undefined || o === null) return undefined;
        const a = new Float64Array(43);
        const p = o.position, q = o.quaternion, s = o.scale;
        a[0] = p.x; a[1] = p.y; a[2] = p.z;
        a[3] = q.x; a[4] = q.y; a[5] = q.z; a[6] = q.w;
        a[7] = s.x; a[8] = s.y; a[9] = s.z;
        a.set(o.matrixWorld.elements, 10);
        if (o.parent) { a[26] = 1; a.set(o.parent.matrixWorld.elements, 27); }
        return a;
    }
    /// `[matrixWorld, projectionMatrixInverse, ortho, near, far, fov, zoom, top, bottom]`.
    _cameraState() {
        const c = this._camera;
        const a = new Float64Array(39);
        if (!c) return a;
        a.set(c.matrixWorld.elements, 0);
        a.set(c.projectionMatrixInverse.elements, 16);
        a[32] = c.isOrthographicCamera ? 1 : 0;
        a[33] = c.near; a[34] = c.far; a[35] = c.fov ?? 50; a[36] = c.zoom ?? 1;
        a[37] = c.top ?? 1; a[38] = c.bottom ?? -1;
        return a;
    }

    updateMatrixWorld(force) {
        if (this._w && this._camera) {
            const object = this._object;
            if (object !== undefined && object !== null) {
                object.updateMatrixWorld();
                if (object.parent === null) console.error('TransformControls: The attached 3D object must be a part of the scene graph.');
            }
            this._camera.updateMatrixWorld();
            if (this.matrixAutoUpdate) this.updateMatrix();
            const world = this.parent ? _tcMatrix.multiplyMatrices(this.parent.matrixWorld, this.matrix) : this.matrix;
            this._w.updateMatrixWorld(this._objectState(), this._cameraState(), Float64Array.from(world.elements));
            this._readWorld();
            this._applyGizmo();
        }
        super.updateMatrixWorld(force);
    }
    /// The handles' and materials' state from the last update onto the
    /// objects (only what changed), and the plane's pose.
    _applyGizmo() {
        // Only the current mode's gizmo and helper show.
        const shown = this._w.groupVisibility();
        for (let i = 0; i < shown.length; i++) this._groups[i].visible = shown[i];
        for (const c of this._w.handleChanges()) { // glue: marshal
            const h = this._handles[c.index];
            h.position.fromArray(c.position);
            h.quaternion.fromArray(c.quaternion);
            h.scale.fromArray(c.scale);
            h.visible = c.visible;
        }
        for (const c of this._w.materialChanges()) { // glue: marshal
            const mat = this._materials[c.index];
            mat.color?.setHex(c.color);
            mat.opacity = c.opacity;
            mat._w?.setOpacity?.(mat.opacity);
            _materialChanged(mat);
        }
        const p = this._w.planeTransform();
        this._plane.position.set(p[0], p[1], p[2]);
        this._plane.quaternion.set(p[3], p[4], p[5], p[6]);
    }

    pointerHover(pointer) {
        if (!this._w.wantsHover()) return;
        if (pointer !== null) this._raycaster.setFromCamera(pointer, this._camera);
        const picker = this._gizmo.picker[this.mode];
        const hits = picker ? this._raycaster.intersectObject(picker, true) : [];
        const names = [], visible = [];
        for (const h of hits) { names.push(h.object.name); visible.push(h.object.visible); } // glue: marshal
        this._emit(this._w.pointerHoverHits(names, Uint8Array.from(visible)));
    }
    pointerDown(pointer) {
        const o = this._object;
        if (o !== undefined && o !== null && !this.dragging && (pointer == null || pointer.button === 0) && this.axis !== null) {
            if (pointer !== null) this._raycaster.setFromCamera(pointer, this._camera);
            o.updateMatrixWorld();
            o.parent?.updateMatrixWorld();
        }
        this._emit(this._w.pointerDown(pointer != null, pointer?.x ?? 0, pointer?.y ?? 0, pointer?.button ?? 0,
            this._objectState(), this._cameraState()));
    }
    pointerMove(pointer) {
        if (pointer !== null && this.dragging && this.axis !== null && pointer.button === -1) {
            this._raycaster.setFromCamera(pointer, this._camera);
        }
        this._emit(this._w.pointerMove(pointer != null, pointer?.x ?? 0, pointer?.y ?? 0, pointer?.button ?? -1,
            this._objectState(), this._cameraState()));
    }
    pointerUp(pointer) {
        this._emit(this._w.pointerUp(pointer != null, pointer?.button ?? 0));
    }
    dispose() {
        const d = this.domElement;
        if (d?.removeEventListener) {
            d.removeEventListener('pointerdown', this._onPointerDown);
            d.removeEventListener('pointermove', this._onPointerHover);
            d.removeEventListener('pointermove', this._onPointerMove);
            d.removeEventListener('pointerup', this._onPointerUp);
        }
        this.traverse((child) => {
            child.geometry?.dispose?.();
            child.material?.dispose?.();
        });
    }
    attach(object) {
        this.object = object;
        this.visible = true;
        return this;
    }
    detach() {
        this.object = undefined;
        this.visible = false;
        this.axis = null;
        return this;
    }
    reset() {
        if (!this.enabled) return;
        this._emit(this._w.reset());
    }
    getRaycaster() { return this._raycaster; }
    /// three.js r169+ splits the gizmo off as `getHelper()`; in r165 the
    /// control is the scene object itself, so both spellings work.
    getHelper() { return this; }
    getMode() { return this.mode; }
    setMode(mode) { this.mode = mode; }
    setTranslationSnap(translationSnap) { this.translationSnap = translationSnap; }
    setRotationSnap(rotationSnap) { this.rotationSnap = rotationSnap; }
    setScaleSnap(scaleSnap) { this.scaleSnap = scaleSnap; }
    setSize(size) { this.size = size; }
    setSpace(space) { this.space = space; }
}
// The properties three.js defines with `defineProperty`: held in Rust, a
// `<name>-changed` and a `change` event when one changes.
for (const name of _tcRustProps) {
    Object.defineProperty(TransformControls.prototype, name, {
        get() { return this._w ? this._w.getProperty(name) : undefined; },
        set(v) { if (this._w) this._emit(this._w.setProperty(name, v)); },
        configurable: true,
    });
}
export { TransformControlsGizmo, TransformControlsPlane };

// Render targets — a stub class so user code that calls
// `renderer.setRenderTarget(rt); renderer.render(...); renderer.setRenderTarget(null);`
// doesn't throw. Future: route to a wgpu off-screen Texture.
export class WebGLRenderTarget {
    constructor(width = 1, height = 1, opts = {}) {
        this.width = width; this.height = height;
        this.type = opts.type ?? UnsignedByteType;
        this._halfFloat = this.type === HalfFloatType;
        this.texture = new Texture();
        // three.js: `options.colorSpace` is the texture's (default none).
        if (opts.colorSpace !== undefined) this.texture.colorSpace = opts.colorSpace;
        this.depthBuffer = opts.depthBuffer !== false;
        this.stencilBuffer = opts.stencilBuffer ?? false;
        // three.js: MSAA for this target, whatever the renderer's `antialias`.
        this.samples = opts.samples ?? 0;
        // _w is the wgpu-backed RenderTarget. It's created lazily on first
        // setRenderTarget call because we need the renderer's device to
        // allocate the matching wgpu texture format.
        this._w = null;
    }
    // three.js reallocates at the new size; the wasm target keeps its id, so
    // `texture` — and every material sampling it — follows.
    setSize(w, h) {
        this.width = w;
        this.height = h;
        this._w?.setSize(...shimRenderTargetSize(w, h));
    }
    clone() {
        return new WebGLRenderTarget(this.width, this.height, {
            depthBuffer: this.depthBuffer,
            stencilBuffer: this.stencilBuffer,
            type: this.type,
            colorSpace: this.texture?.colorSpace,
            samples: this.samples,
        });
    }
    dispose() { this._w = null; }
}
export class WebGLCubeRenderTarget extends WebGLRenderTarget {
    constructor(size = 256, opts = {}) {
        super(size, size, opts);
        this.isWebGLCubeRenderTarget = true;
        // Will be lazy-allocated on first CubeCamera.update via the renderer.
        this._w_cube = null;
        this._cubeSide = size;
        // The .texture is a CubeTexture sampled from this RT. We construct it
        // with a 1×1 white placeholder; the real cube view binds at sample time.
        const w = shimTextureWhitePixel();
        this.texture = new CubeTexture(1, w, w, w, w, w, w);
    }
}
export class WebGL3DRenderTarget extends WebGLRenderTarget {}

// ---- Pass 8: animation tracks + curves + misc ----

// Side constants re-exported at top of module (see FrontSide/BackSide/DoubleSide above).

// ---- Pass 9: constants + MathUtils ----
/// `setQuaternionFromProperEuler`'s orders, numbered as `PROPER_EULER_ORDERS`.
const _PROPER_EULER_ORDERS = [ 'XYX', 'YZY', 'ZXZ', 'XZX', 'YXY', 'ZYZ' ];
/// `generateUUID`'s generator, seeded from `Math.random()` on first use.
let _uuidSeeded = false;
export const MathUtils = {
    DEG2RAD: Math.PI / 180, RAD2DEG: 180 / Math.PI,
    generateUUID() {
        if ( ! _uuidSeeded ) {
            mathUtilsSeedUuid( _jsRandom() );
            _uuidSeeded = true;
        }
        return mathUtilsGenerateUuid();
    },
    clamp: mathUtilsClamp,
    euclideanModulo: mathUtilsEuclideanModulo,
    mapLinear: mathUtilsMapLinear,
    inverseLerp: mathUtilsInverseLerp,
    lerp: mathUtilsLerp,
    damp: mathUtilsDamp,
    pingpong: (x, length = 1) => mathUtilsPingpong(x, length),
    smoothstep: mathUtilsSmoothstep,
    smootherstep: mathUtilsSmootherstep,
    randInt: (low, high) => mathUtilsRandInt(low, high, _jsRandom()),
    randFloat: (low, high) => mathUtilsRandFloat(low, high, _jsRandom()),
    randFloatSpread: (range) => mathUtilsRandFloatSpread(range, _jsRandom()),
    seededRandom: (s) => mathUtilsSeededRandom(s),
    degToRad: mathUtilsDegToRad,
    radToDeg: mathUtilsRadToDeg,
    isPowerOfTwo: mathUtilsIsPowerOfTwo,
    ceilPowerOfTwo: mathUtilsCeilPowerOfTwo,
    floorPowerOfTwo: mathUtilsFloorPowerOfTwo,
    setQuaternionFromProperEuler(q, a, b, c, order) {
        if (mathUtilsSetQuaternionFromProperEuler(a, b, c, _PROPER_EULER_ORDERS.indexOf(order))) q._fromScratch();
        else console.warn('THREE.MathUtils: .setQuaternionFromProperEuler() encountered an unknown order: ' + order);
    },
    normalize: _normalize,
    denormalize: _denormalize,
};
export const REVISION = '165';
// ColorManagement: three.js r165's, defined with Color near the top.

// Object3D (defined with the scene graph, above) dispatches three.js's events.
Object.assign(Object3D.prototype, EventDispatcherMixin);
/// Add three.js's event methods to `proto`, keeping any it defines itself.
function _mixEvents(proto) {
    // Runs as the module loads, before the wasm: the mixin goes on, then what
    // `proto` defined itself goes back over it. (A subclass's inherited
    // methods are the mixin's, mixed into its base first.)
    const own = Object.getOwnPropertyDescriptors(proto);
    Object.assign(proto, EventDispatcherMixin);
    Object.defineProperties(proto, own);
}
// Geometries and textures dispatch `dispose`, as three.js's do.
for (const C of [BufferGeometry, Texture, DataTexture, CanvasTexture]) _mixEvents(C.prototype);
// OrbitControls (and MapControls) dispatch `start` / `change` / `end`.
Object.assign(OrbitControls.prototype, EventDispatcherMixin);

// ---- Stubs for the remaining three.js API surface ----
// Base classes (used by `instanceof` checks in user code).
export class Material {
    constructor() {
        this.type = 'Material';
        this.uuid = MathUtils.generateUUID();
        this.opacity = 1; this.transparent = false; this.side = 0;
        this.visible = true; this.uniforms = {};
        this.userData = {};
        this.alphaTest = 0; this.alphaToCoverage = false;
        this.blending = 1; // NormalBlending
        this.depthTest = true; this.depthWrite = true;
        this.colorWrite = true; this.toneMapped = true;
        this.wireframe = false;
        this.needsUpdate = false;
        this.version = 0;
        // onBeforeCompile is called once per shader build by three.js. Our wgpu
        // pipeline doesn't recompile shaders from GLSL strings, but we still
        // invoke the callback with a fake `shader` object so user code that
        // sets `shader.uniforms.foo` for later reading works correctly.
        this.onBeforeCompile = null;
    }
    clone() { return new this.constructor().copy(this); }
    copy(other) {
        // The keys `other` defines, chosen in Rust, copied across.
        const keys = shimMaterialCopyKeys();
        const defined = new Uint32Array(keys.length);
        for (let i = 0; i < keys.length; i++) defined[i] = other[keys[i]] !== undefined;
        for (const i of shimFlagged(defined)) this[keys[i]] = other[keys[i]];
        this.uniforms = { ...other.uniforms };
        this.userData = JSON.parse(JSON.stringify(other.userData || {}));
        return this;
    }
    /// three.js `dispose()`: tells its listeners. The GPU state a material
    /// makes (pipelines, bind groups) is shared by shader and dropped by the
    /// renderer once nothing draws with it.
    dispose() { this.dispatchEvent?.({ type: 'dispose' }); }
    setValues(v) { Object.assign(this, v); return this; }
    customProgramCacheKey() { return this.uuid; }
    // Run user's onBeforeCompile if set, with a shader-shaped object they
    // can mutate. Their string-replacements on vertexShader/fragmentShader
    // are captured but don't recompile our WGSL pipeline; their uniform
    // additions ARE captured on `material.userData.shader` for later read.
    _runOnBeforeCompile() {
        if (typeof this.onBeforeCompile !== 'function' || this._compiledOnce) return;
        const shader = {
            uniforms: { ...this.uniforms },
            vertexShader: '/* threers wgsl pipeline */',
            fragmentShader: '/* threers wgsl pipeline */',
            defines: {},
        };
        try { this.onBeforeCompile(shader, this); } catch (_e) {}
        this.userData.shader = shader;
        this.uniforms = shader.uniforms;
        this._compiledOnce = true;
    }
}
_mixEvents(Material.prototype);
export class LightShadow { constructor(camera) { this.camera = camera; this.bias = 0; this.normalBias = 0; this.radius = 1; this.blurSamples = 8; this.mapSize = new Vector2(512, 512); this.map = null; this.matrix = new Matrix4(); } }
/// three.js `LightProbe`: diffuse light as a `SphericalHarmonics3`.
export class LightProbe extends Light {
    constructor(sh = new SphericalHarmonics3(), intensity = 1) {
        super(undefined, intensity);
        this.isLightProbe = true;
        this.type = 'LightProbe';
        this.sh = sh;
    }
    copy(source, recursive) {
        super.copy(source, recursive);
        this.sh.copy(source.sh);
        return this;
    }
}

// Cameras.
export class ArrayCamera extends PerspectiveCamera { constructor(cameras = []) { super(); this.cameras = cameras; this.isArrayCamera = true; } }
export class StereoCamera {
    constructor() {
        this.type = 'StereoCamera';
        this.aspect = 1;
        this.eyeSep = 0.064;
        this.cameraL = new PerspectiveCamera();
        this.cameraR = new PerspectiveCamera();
    }
    /** three.js StereoCamera.update(camera) — builds left/right from a master cam. */
    update(camera) {
        if (!camera) return;
        if (typeof camera._sync === 'function') camera._sync();
        camera.updateWorldMatrix?.(true, false);
        const eye = new Vector3().setFromMatrixPosition(camera.matrixWorld);
        const forward = camera.getWorldDirection(new Vector3());
        const up = new Vector3(0, 1, 0).applyQuaternion(camera.getWorldQuaternion(new Quaternion()));
        // [left eye xyz, right eye xyz, target xyz, aspect]
        const s = shimStereoEyes(eye.toArray(), forward.toArray(), up.toArray(), this.eyeSep, camera.aspect, this.aspect);
        const apply = (cam, at) => {
            cam.fov = camera.fov ?? camera._fov ?? 50;
            cam.aspect = s[9];
            cam.near = camera.near;
            cam.far = camera.far;
            cam.position.fromArray(s, at);
            cam.lookAt(s[6], s[7], s[8]);
            cam.updateProjectionMatrix?.();
            cam._sync?.();
        };
        apply(this.cameraL, 0);
        apply(this.cameraR, 3);
    }
}
export class CubeCamera extends Object3D {
    constructor(near = 0.1, far = 1000, renderTarget = null) {
        super();
        this.near = near; this.far = far;
        this.renderTarget = renderTarget;
        this.coordinateSystem = 2000;
        // 6 perspective cameras pointing in the cube face directions: per
        // face a look direction then an up.
        const faces = shimCubeCameraFaces();
        const mk = (face) => {
            const cam = new PerspectiveCamera(90, 1, near, far);
            cam._lookAt = new Vector3().fromArray(faces, face * 6);
            cam.up = new Vector3().fromArray(faces, face * 6 + 3);
            return cam;
        };
        this.cameraPX = mk(0);
        this.cameraNX = mk(1);
        this.cameraPY = mk(2);
        this.cameraNY = mk(3);
        this.cameraPZ = mk(4);
        this.cameraNZ = mk(5);
    }
    update(renderer, scene) {
        const rt = this.renderTarget;
        if (!rt) return;
        if (!rt._w_cube) {
            rt._w_cube = new WebCubeRenderTarget(renderer._w, rt._cubeSide);
            // Tag the texture so `scene.environment = rt.texture` finds the cube RT id.
            rt.texture._cubeRTId = rt._w_cube.id;
        }
        const cams = [this.cameraPX, this.cameraNX, this.cameraPY, this.cameraNY, this.cameraPZ, this.cameraNZ];
        // Rendered from the cube camera's world position, as three.js's are.
        this.updateWorldMatrix(true, false);
        const p = new Vector3().setFromMatrixPosition(this.matrixWorld);
        for (let i = 0; i < 6; i++) { // glue: marshal
            const cam = cams[i];
            cam.position.copy(p);
            const t = new Vector3().fromArray(shimCubeFaceTarget(p.x, p.y, p.z, i));
            cam._lookAtTarget = t;
            cam._w.setPosition(p.x, p.y, p.z);
            // Push the face camera's specific up vector before lookAt; +Y/-Y
            // views require non-(0,1,0) ups or the view matrix is degenerate.
            cam._w.setUp(cam.up.x, cam.up.y, cam.up.z);
            cam._w.lookAt(t.x, t.y, t.z);
            scene._syncTransforms(cam);
            renderer._w.renderToCubeFace(scene._w, cam._w, rt._w_cube, i);
        }
    }
}

// Material variants (stubs that map onto closest existing material).
export class LineDashedMaterial extends LineBasicMaterial {
    constructor(opts = {}) {
        super(opts);
        this.dashSize = opts.dashSize ?? 3;
        this.gapSize = opts.gapSize ?? 1;
        this.scale = opts.scale ?? 1;
        this._isLineDashed = true;
        this._w = WebMaterial.lineDashed(_matColor(opts), this.scale, this.dashSize, this.gapSize);
    }
}
export class MeshMatcapMaterial {
    constructor(opts = {}) {
        this._w = WebMaterial.matcap(_matColor(opts));
        _applyCommon(this._w, opts);
        _bindMapSlot(this, 'matcap', 'setMatcap', 'setMatcapData', opts.matcap);
        _bindMapSlot(this, 'map', 'setMap', 'setMapData', opts.map);
        _bindMapSlot(this, 'alphaMap', 'setAlphaMap', 'setAlphaMapData', opts.alphaMap);
        _initMaterialBase(this, opts);
    }
}
export class MeshDistanceMaterial {
    constructor(opts = {}) {
        this.referencePosition = opts?.referencePosition || new Vector3();
        this.nearDistance = opts?.nearDistance ?? 1;
        this.farDistance = opts?.farDistance ?? 1000;
        this._w = WebMaterial.distance(
            this.referencePosition.x, this.referencePosition.y, this.referencePosition.z,
            this.nearDistance, this.farDistance
        );
        _initMaterialBase(this, opts);
    }
}
export class ShadowMaterial {
    constructor(opts = {}) {
        this._w = WebMaterial.shadow(opts?.opacity ?? 1);
        this.transparent = true;
        this.opacity = opts?.opacity ?? 1;
        // three.js `ShadowMaterial.color`: what the shadow is drawn in
        // (black by default)
        _initMaterialBase(this, { ...opts, color: opts?.color ?? 0x000000 });
        // the wasm material starts black; the base remembers this colour as sent
        const c = this.color;
        if (c.r || c.g || c.b) this._w.setColor?.(new WebColor(c.r, c.g, c.b));
    }
}

// Textures + variants.
export class DepthTexture extends Texture { constructor(w, h) { super(w, h, new Uint8Array(w * h * 4)); this.isDepthTexture = true; } }
export class VideoTexture extends Texture {
    constructor(video) {
        super();
        this.image = video;
        this.isVideoTexture = true;
        // Frames are drawn through a canvas, top row first — see CanvasTexture.
        this.flipY = true;
        this._topRowFirst = true;
        this._canvas = _frameCanvas();
        this._ctx = this._canvas ? this._canvas.getContext('2d') : null;
        this.needsUpdate = false;
    }
    _syncUv() {
        if (_syncTextureUv(this)) _rebindTexture(this);
    }
    _gpuVideo(video) {
        const proto = WebDataTexture.prototype;
        const streamed = !!(WebDataTexture.newStreamed && proto?.writeVideo);
        const w = video.videoWidth, h = video.videoHeight;
        // 0 fall back to a canvas, 1 a new streamed texture, 2 the one it has.
        const plan = shimVideoGpuPlan(streamed, w, h, video.readyState, !!(this._w && this._gpu), this._lw, this._lh);
        if (plan === 0) return false;
        if (plan === 1) {
            this._w = WebDataTexture.newStreamed(w, h);
            this._gpu = true;
            this._lw = w;
            this._lh = h;
            this._fresh = true;
            this._syncUv();
        }
        // Copy only when the video has a new frame, where the browser says.
        const callbacks = typeof video.requestVideoFrameCallback === 'function';
        if (callbacks && !this._watching) {
            this._watching = true;
            const watch = () => {
                this._fresh = true;
                video.requestVideoFrameCallback(watch);
            };
            video.requestVideoFrameCallback(watch);
        }
        if (!shimVideoShouldCopy(callbacks, !!this._fresh)) return true;
        if (!this._w.writeVideo(video)) return false;
        this._fresh = false;
        this.needsUpdate = true;
        return true;
    }
    update() {
        const video = this.image;
        if (!video) return;
        // The fast path: the browser's own decoded frame (hardware where it
        // has it) copied into the texture GPU to GPU. Nothing comes back to
        // the CPU, which is what lets 4K and 8K play; and with
        // requestVideoFrameCallback only new frames are copied.
        if (this._gpuVideo(video)) return;
        const canvas = this._canvas;
        const ctx = this._ctx;
        if (!canvas || !ctx) return;
        const [w, h] = shimVideoCanvasSize(video.videoWidth, video.videoHeight);
        if (canvas.width !== w) canvas.width = w;
        if (canvas.height !== h) canvas.height = h;
        if (shimVideoHasFrame(video.readyState)) {
            try { ctx.drawImage(video, 0, 0, w, h); } catch (_err) { /* seek */ }
        } else {
            ctx.fillStyle = '#000';
            ctx.fillRect(0, 0, w, h);
        }
        const data = ctx.getImageData(0, 0, w, h).data;
        const byteLen = data.length;
        if (!this._buf || this._buf.length !== byteLen) {
            this._buf = new Uint8Array(byteLen);
        }
        this._buf.set(data);
        if (this._w && this._lw === w && this._lh === h) {
            // A streamed texture takes the frame into the GPU texture it
            // already has; `replaceRgba` makes a new one each time.
            const done = this._w.writeFrame ? this._w.writeFrame(this._buf)
                : (this._w.replaceRgba && this._w.replaceRgba(this._buf));
            if (done) {
                this.needsUpdate = true;
                return;
            }
        }
        if (WebDataTexture.newStreamed) {
            this._w = WebDataTexture.newStreamed(w, h);
            this._gpu = false;
            this._w.writeFrame(this._buf);
        } else {
            this._w = new WebDataTexture(w, h, this._buf);
        }
        this._lw = w;
        this._lh = h;
        this._syncUv();
        this.needsUpdate = true;
    }
}
export class CompressedTexture extends Texture { constructor(mipmaps = [], w = 1, h = 1) { super(); this.mipmaps = mipmaps; this.image = { width: w, height: h }; this.isCompressedTexture = true; } }
export class CompressedArrayTexture extends CompressedTexture {}
export class CompressedCubeTexture extends CompressedTexture {}
/// three.js `Data3DTexture`: voxels, x fastest, then y, then z. Bound to a
/// `ShaderMaterial` (`volumes`, `setVolume`) as `u_vol0` / `u_vol1`, a WGSL
/// `texture_3d<f32>` sampled with `u_vol_samp`.
///
/// Not a `DataTexture`: it used to be one, which handed `w·h·d` one-channel
/// voxels to the 2-D path as a `w×h` RGBA image. Defaults are three.js's:
/// `RedFormat`, `UnsignedByteType`, nearest filtering, clamped in all three
/// axes; `needsUpdate = true` re-uploads (it bumps `version`).
export class Data3DTexture {
    constructor(data = null, width = 1, height = 1, depth = 1) {
        this.isTexture = true;
        this.isData3DTexture = true;
        this.uuid = MathUtils.generateUUID();
        this.name = '';
        this.image = { data, width, height, depth };
        // format, type, magFilter, minFilter, wrapS / wrapT / wrapR,
        // generateMipmaps, flipY, unpackAlignment.
        Object.assign(this, shimData3DTextureDefaults(data instanceof Float32Array));
        this.userData = {};
        this.version = 0;
    }
    set needsUpdate(v) { if (v) this.version = shimTextureNextVersion(this.version); }
    get needsUpdate() { return false; }
    clone() {
        const t = new Data3DTexture(this.image.data, this.image.width, this.image.height, this.image.depth);
        Object.assign(t, { format: this.format, type: this.type, magFilter: this.magFilter, minFilter: this.minFilter });
        return t;
    }
    dispose() {}
}
export class DataArrayTexture extends DataTexture {}
export class FramebufferTexture extends Texture { constructor(w, h) { super(w, h, new Uint8Array(w * h * 4)); this.isFramebufferTexture = true; } }
/// three.js `Source`: a texture's image data, shared between textures;
/// `needsUpdate = true` bumps `version`.
export class Source {
    constructor(data = null) {
        this.isSource = true;
        this.uuid = MathUtils.generateUUID();
        this.data = data;
        this.dataReady = true;
        this.version = 0;
    }
    set needsUpdate(v) { if (v === true) this.version = shimTextureNextVersion(this.version); }
    get needsUpdate() { return false; }
    toJSON() { return { uuid: this.uuid }; }
}

// Buffer-attribute typed subclasses (all behave the same — just enforce a typed array on creation).
// `half`: a Float16BufferAttribute, whose Uint16Array holds half-float bits that
// getX / setX convert (three.js's `fromHalfFloat` / `toHalfFloat`).
function _typedBufferAttr(Ctor, half = false) { return class extends BufferAttribute { constructor(arr, itemSize, normalized = false) { super(arr instanceof Ctor ? arr : new Ctor(arr), itemSize, normalized); this._half = half; } }; }
export class Int8BufferAttribute    extends _typedBufferAttr(Int8Array)    {}
export class Int16BufferAttribute   extends _typedBufferAttr(Int16Array)   {}
export class Int32BufferAttribute   extends _typedBufferAttr(Int32Array)   {}
export class Uint8BufferAttribute   extends _typedBufferAttr(Uint8Array)   {}
export class Uint8ClampedBufferAttribute extends _typedBufferAttr(Uint8ClampedArray) {}
export class Uint16BufferAttribute  extends _typedBufferAttr(Uint16Array)  {}
export class Uint32BufferAttribute  extends _typedBufferAttr(Uint32Array)  {}
export class Float16BufferAttribute extends _typedBufferAttr(Uint16Array, true) {}
export class Float32BufferAttribute extends _typedBufferAttr(Float32Array) {}
export class Float64BufferAttribute extends _typedBufferAttr(Float64Array) {}
export class InstancedBufferAttribute extends BufferAttribute { constructor(arr, itemSize, normalized = false, meshPerAttribute = 1) { super(arr, itemSize); this.meshPerAttribute = meshPerAttribute; } }
// three.js r165 `MathUtils.denormalize` / `normalize`: an integer component
// of a `normalized` attribute to its float value, and back.
function _denormalize(value, array) { return shimAttrDecode(value, _arrayKind(array), true); }
function _normalize(value, array) { return shimAttrEncode(value, _arrayKind(array), true); }
/// three.js r165 `InterleavedBuffer`: one array holding several attributes,
/// `stride` elements a vertex. The renderer's vertex buffers are its own
/// packing (see `GpuMesh`), so this is de-interleaved where geometry crosses
/// into Rust (`_attrPacked`); `needsUpdate` re-syncs every geometry drawing
/// any attribute of the buffer.
export class InterleavedBuffer {
    constructor(array, stride) {
        this.isInterleavedBuffer = true;
        this.array = array;
        this.stride = stride;
        this.count = array !== undefined ? shimAttrItemCount(array.length, stride, false) : 0;
        this.usage = 35044; // StaticDrawUsage
        this._updateRange = { offset: 0, count: -1 };
        this.updateRanges = [];
        this.version = 0;
        this.uuid = MathUtils.generateUUID();
        /// The geometries (and instanced meshes) drawing an attribute of this
        /// buffer, told when it is flagged `needsUpdate`.
        this._owners = new Set();
    }
    onUploadCallback() {}
    set needsUpdate(value) {
        if (value !== true) return;
        this.version = shimNextVersion(this.version);
        for (const owner of this._owners) owner._attributeChanged?.(this); // glue: marshal
    }
    get updateRange() { return this._updateRange; }
    setUsage(value) { this.usage = value; return this; }
    addUpdateRange(start, count) { this.updateRanges.push({ start, count }); }
    clearUpdateRanges() { this.updateRanges.length = 0; }
    copy(source) {
        this.array = new source.array.constructor(source.array);
        this.count = source.count;
        this.stride = source.stride;
        this.usage = source.usage;
        return this;
    }
    copyAt(index1, attribute, index2) {
        for (let i = 0, l = this.stride; i < l; i++) this.array[index1 * this.stride + i] = attribute.array[index2 * attribute.stride + i];
        return this;
    }
    set(value, offset = 0) { this.array.set(value, offset); return this; }
    clone(data) {
        if (data.arrayBuffers === undefined) data.arrayBuffers = {};
        if (this.array.buffer._uuid === undefined) this.array.buffer._uuid = MathUtils.generateUUID();
        if (data.arrayBuffers[this.array.buffer._uuid] === undefined) {
            data.arrayBuffers[this.array.buffer._uuid] = this.array.slice(0).buffer;
        }
        const array = new this.array.constructor(data.arrayBuffers[this.array.buffer._uuid]);
        const ib = new this.constructor(array, this.stride);
        ib.setUsage(this.usage);
        return ib;
    }
    onUpload(callback) { this.onUploadCallback = callback; return this; }
    toJSON(data) {
        if (data.arrayBuffers === undefined) data.arrayBuffers = {};
        if (this.array.buffer._uuid === undefined) this.array.buffer._uuid = MathUtils.generateUUID();
        if (data.arrayBuffers[this.array.buffer._uuid] === undefined) {
            data.arrayBuffers[this.array.buffer._uuid] = Array.from(new Uint32Array(this.array.buffer));
        }
        return { uuid: this.uuid, buffer: this.array.buffer._uuid, type: this.array.constructor.name, stride: this.stride };
    }
}
/// three.js r165 `InterleavedBufferAttribute`: `itemSize` components at
/// `offset` within each `stride` of `data`.
export class InterleavedBufferAttribute {
    constructor(interleavedBuffer, itemSize, offset, normalized = false) {
        this.isInterleavedBufferAttribute = true;
        this.name = '';
        this.data = interleavedBuffer;
        this.itemSize = itemSize;
        this.offset = offset;
        this.normalized = normalized;
    }
    get count() { return this.data.count; }
    get array() { return this.data.array; }
    set needsUpdate(value) { this.data.needsUpdate = value; }
    /// Who to tell on `needsUpdate`: the buffer's, since that is shared.
    get _owners() { return this.data._owners; }
    applyMatrix4(m) { return _attrTransform(this, m, 1); }
    applyNormalMatrix(m) { return _attrTransform(this, m, 2); }
    transformDirection(m) { return _attrTransform(this, m, 3); }
    getComponent(index, component) { return _attrGet(this, this.array[index * this.data.stride + this.offset + component]); }
    setComponent(index, component, value) {
        this.data.array[index * this.data.stride + this.offset + component] = _attrPut(this, value);
        return this;
    }
    setX(index, x) { return this.setComponent(index, 0, x); }
    setY(index, y) { return this.setComponent(index, 1, y); }
    setZ(index, z) { return this.setComponent(index, 2, z); }
    setW(index, w) { return this.setComponent(index, 3, w); }
    getX(index) { return this.getComponent(index, 0); }
    getY(index) { return this.getComponent(index, 1); }
    getZ(index) { return this.getComponent(index, 2); }
    getW(index) { return this.getComponent(index, 3); }
    setXY(index, x, y) { return this.setX(index, x).setY(index, y); }
    setXYZ(index, x, y, z) { return this.setXY(index, x, y).setZ(index, z); }
    setXYZW(index, x, y, z, w) { return this.setXYZ(index, x, y, z).setW(index, w); }
    /// The raw (still normalized-integer) components, packed `itemSize` a vertex.
    _deinterleaved() { return _attrKernels(this).gather(this.array, ..._attrLayout(this)); }
    clone(data) {
        if (data === undefined) {
            const out = new BufferAttribute(new this.array.constructor(this._deinterleaved()), this.itemSize, this.normalized);
            out.normalized = this.normalized;
            return out;
        }
        if (data.interleavedBuffers === undefined) data.interleavedBuffers = {};
        if (data.interleavedBuffers[this.data.uuid] === undefined) {
            data.interleavedBuffers[this.data.uuid] = this.data.clone(data);
        }
        return new InterleavedBufferAttribute(data.interleavedBuffers[this.data.uuid], this.itemSize, this.offset, this.normalized);
    }
    toJSON(data) {
        if (data === undefined) {
            return { itemSize: this.itemSize, type: this.array.constructor.name, array: Array.from(this._deinterleaved()), normalized: this.normalized };
        }
        if (data.interleavedBuffers === undefined) data.interleavedBuffers = {};
        if (data.interleavedBuffers[this.data.uuid] === undefined) {
            data.interleavedBuffers[this.data.uuid] = this.data.toJSON(data);
        }
        return { isInterleavedBufferAttribute: true, itemSize: this.itemSize, data: this.data.uuid, offset: this.offset, normalized: this.normalized };
    }
}
export class InstancedInterleavedBuffer extends InterleavedBuffer {
    constructor(array, stride, meshPerAttribute = 1) {
        super(array, stride);
        this.isInstancedInterleavedBuffer = true;
        this.meshPerAttribute = meshPerAttribute;
    }
    copy(source) { super.copy(source); this.meshPerAttribute = source.meshPerAttribute; return this; }
    clone(data) { const ib = super.clone(data); ib.meshPerAttribute = this.meshPerAttribute; return ib; }
    toJSON(data) {
        const json = super.toJSON(data);
        json.isInstancedInterleavedBuffer = true;
        json.meshPerAttribute = this.meshPerAttribute;
        return json;
    }
}
/// An attribute's components packed `itemSize` a vertex, as the Rust
/// geometry takes them: the attribute's own array, or for an
/// `InterleavedBufferAttribute` its components gathered out of the shared
/// buffer — converted to float as the GPU's vertex fetch would
/// (`normalized` integers to [0, 1] / [-1, 1]). Plain attributes are returned
/// as they are; their arrays are already packed.
function _attrPacked(attr) {
    if (!attr?.array || !(attr.isInterleavedBufferAttribute || attr.normalized || attr._half)) return attr?.array;
    return _attrKernels(attr).packed(attr.array, ..._attrLayout(attr));
}
export class GLBufferAttribute { constructor(buf, type, itemSize, elementSize, count) { this.buffer = buf; this.type = type; this.itemSize = itemSize; this.elementSize = elementSize; this.count = count; } }
export class InstancedBufferGeometry extends BufferGeometry { constructor() { super(); this.instanceCount = 0; } }

// Lights.
export class AmbientLightProbe extends LightProbe { constructor(color = 0xffffff, intensity = 1) { super(); this.color = new Color(color); this.intensity = intensity; this._isLight = true; this._w = WebLight.ambient(_color(color), intensity); } }
export class HemisphereLightProbe extends LightProbe { constructor(sky = 0xffffff, ground = 0xffffff, intensity = 1) { super(); this.color = new Color(sky); this.groundColor = new Color(ground); this.intensity = intensity; this._isLight = true; this._w = WebLight.hemisphere(_color(sky), _color(ground), intensity); } }
export class DirectionalLightShadow extends LightShadow { constructor() { super(new OrthographicCamera(-5, 5, 5, -5, 0.5, 500)); } }
export class PointLightShadow extends LightShadow { constructor() { super(new PerspectiveCamera(90, 1, 0.5, 500)); } }
export class SpotLightShadow extends LightShadow { constructor() { super(new PerspectiveCamera(90, 1, 0.5, 500)); this.focus = 1; } }

// Objects. BatchedMesh is the real impl above (per-geom InstancedMesh pool).
/// three.js `LOD`, over the Rust core's (`Object3D::lod`): the levels are
/// sent to the node, the renderer picks one per draw from the camera, and
/// what it picked is read back into the levels' `visible` and
/// `getCurrentLevel()`; `update(camera)` asks Rust the same. Both divide the
/// distance by the camera's `zoom`, as three.js does. Raycasts as three.js's
/// does.
export class LOD extends Object3D {
    constructor() {
        super();
        this._currentLevel = 0;
        this.type = 'LOD';
        Object.defineProperties(this, {
            levels: { enumerable: true, value: [] },
            isLOD: { value: true },
        });
        this._autoUpdate = true;
        /// The level objects in the order last sent, to read visibility back onto.
        this._sentLevels = [];
    }
    get autoUpdate() { return this._autoUpdate; }
    set autoUpdate(v) { v = !!v; if (v !== this._autoUpdate) { this._autoUpdate = v; this._dirty(_D_DATA); } }
    copy(source) {
        super.copy(source, false);
        for (const level of source.levels) this.addLevel(level.object.clone(), level.distance, level.hysteresis); // glue: marshal
        this.autoUpdate = source.autoUpdate;
        return this;
    }
    addLevel(object, distance = 0, hysteresis = 0) {
        const distances = [];
        for (const level of this.levels) distances.push(level.distance);
        // the distance made positive, and where it goes among the levels
        const [d, at] = shimLodInsert(Float64Array.from(distances), distance);
        this.levels.splice(at, 0, { distance: d, hysteresis, object });
        this.add(object);
        this._dirty(_D_DATA);
        return this;
    }
    getCurrentLevel() {
        const m = this._m;
        return m && m.graph.w.hasNode(m.handle) ? m.graph.w.lodCurrentLevel(m.handle) : this._currentLevel;
    }
    getObjectForDistance(distance) {
        if (this.levels.length === 0) return null;
        const h = this._handle;
        const m = this._m;
        const id = h ? m.graph.w.lodObjectForDistance(h, distance) : undefined;
        return (id !== undefined && m.graph.objectOf(id)) || this.levels[0].object;
    }
    /// three.js `LOD.raycast`: the level for the ray origin's distance,
    /// cast on its own; the raycaster's descent then reaches every level, so
    /// that one's hits come twice, as in three.js.
    raycast(raycaster, intersects) {
        if (this.levels.length > 0) {
            _lodV1.setFromMatrixPosition(this.matrixWorld);
            const distance = raycaster.ray.origin.distanceTo(_lodV1);
            this.getObjectForDistance(distance).raycast(raycaster, intersects);
        }
    }
    update(camera) {
        if (this.levels.length > 1) {
            const h = this._handle;
            if (!h) return;
            const s = _shimScratch();
            camera.matrixWorld.toArray(s, 0);
            this.matrixWorld.toArray(s, 16);
            this._m.graph.w.updateLodAtDistance(h, shimLodCameraDistance(camera.zoom));
            this._readBackLevels();
        }
    }
    /// Copy the levels' visibility, as Rust last chose it, onto the level
    /// objects — quietly: the graph already has it. A level whose visibility
    /// JS has changed since and not yet sent keeps the JS value.
    _readBackLevels() {
        const m = this._m;
        if (!m || !m.graph.w.hasNode(m.handle)) return;
        const sent = this._sentLevels, visible = [], pending = [];
        for (const o of sent) {
            visible.push(o._visible ? 1 : 0);
            pending.push(o._dirtyFlags & _D_VISIBLE ? 1 : 0);
        }
        const now = shimLodReadBack(m.graph.w.lodLevelsVisible(m.handle), Uint8Array.from(visible), Uint8Array.from(pending));
        for (const [i, o] of sent.entries()) o._visible = now[i];
        this._currentLevel = m.graph.w.lodCurrentLevel(m.handle);
    }
    _mirrorKind() { return 'lod'; }
    _mirrorCreate(w) { return w.createLod(); }
    _mirrorContent(w, h, flags, m) {
        if (flags & _D_DATA) {
            w.setLodAutoUpdate(h, this._autoUpdate);
            this._sendLevels(w, h, m);
        }
    }
    _mirrorAfterChildren(w, h, m) { this._sendLevels(w, h, m); }
    /// The levels whose object is still a child here (three.js keeps a level
    /// whose object was removed; with no node under the LOD it has nothing to
    /// show), each mirrored first so it has a node to name.
    _sendLevels(w, h, m) {
        const isChild = [], sent = [];
        for (const l of this.levels) isChild.push(l.object instanceof Object3D && l.object.parent === this ? 1 : 0);
        for (const i of shimLodSentLevels(Uint8Array.from(isChild))) sent.push(this.levels[i]);
        for (const l of sent) _mirrorEnsure(l.object, m.graph); // glue: marshal
        const ids = [], distances = [], hysteresis = [];
        this._sentLevels = [];
        for (const l of sent) {
            this._sentLevels.push(l.object);
            ids.push(l.object._m.id);
            distances.push(l.distance);
            hysteresis.push(l.hysteresis);
        }
        w.setLodLevels(h, new Float64Array(ids), new Float32Array(distances), new Float32Array(hysteresis));
        m.graph.lods.add(this);
    }
}
const _lodV1 = new Vector3();

// Helpers.

// Loaders.
export class Loader extends _Loader {}
export class LoaderUtils { static decodeText(buf) { return new TextDecoder().decode(buf); } static extractUrlBase(url) { const i = url.lastIndexOf('/'); return i < 0 ? './' : url.slice(0, i + 1); } static resolveURL(url, path) { return shimResolveUrl(url, String(path)); } }
export class DataTextureLoader extends _Loader { load(url, onLoad, _onProgress, onError) { new FileLoader(this.manager).setResponseType('arraybuffer').load(url, (buf) => { const tex = new DataTexture(new Uint8Array(buf), 1, 1); onLoad?.(tex); }, undefined, onError); } }
export class CompressedTextureLoader extends _Loader { load(url, onLoad, _onProgress, onError) { new FileLoader(this.manager).setResponseType('arraybuffer').load(url, () => onLoad?.(new CompressedTexture()), undefined, onError); } }
export class ImageBitmapLoader extends _Loader { setOptions(opts) { this.options = opts; return this; } load(url, onLoad, _onProgress, onError) { fetch(`${this.path}${url}`).then(r => r.blob()).then(b => createImageBitmap(b, this.options)).then(onLoad).catch(onError); } }

// Misc.
export class Cache { static add(k, v) { this.files[k] = v; } static get(k) { return this.files[k]; } static remove(k) { delete this.files[k]; } static clear() { this.files = {}; } }
// Assigned, not static class fields: those are ES2022 (Safari 14.1).
Cache.enabled = false;
Cache.files = {};
export class Fog { constructor(color = 0xffffff, near = 1, far = 1000) { this.color = new Color(color); this.near = near; this.far = far; this.isFog = true; } clone() { return new Fog(this.color.getHex(), this.near, this.far); } }
export class FogExp2 { constructor(color = 0xffffff, density = 0.00025) { this.color = new Color(color); this.density = density; this.isFogExp2 = true; } }
/// three.js `SphericalHarmonics3`: nine Vector3 coefficients. The maths is
/// `three_shim::lights::Sh3` (src/wasm/shim_textures.rs): the coefficients go
/// through the scratch buffer at 0..27, an operand SH3 or normal at 27.
export class SphericalHarmonics3 {
    constructor() {
        this.isSphericalHarmonics3 = true;
        this.coefficients = [];
        for (let i = 0; i < 9; i++) this.coefficients.push(new Vector3());
    }
    set(coefficients) {
        for (let i = 0; i < 9; i++) { // glue: marshal
            this.coefficients[i].copy(coefficients[i]);
        }
        return this;
    }
    zero() {
        for (const c of this.coefficients) { // glue: marshal
            c.set(0, 0, 0);
        }
        return this;
    }
    getAt(normal, target) {
        const s = _shimScratch();
        _sh3Put(s, 0, this);
        _v3Put(s, 27, normal);
        shimSh3GetAt();
        return target.set(s[0], s[1], s[2]);
    }
    getIrradianceAt(normal, target) {
        const s = _shimScratch();
        _sh3Put(s, 0, this);
        _v3Put(s, 27, normal);
        shimSh3GetIrradianceAt();
        return target.set(s[0], s[1], s[2]);
    }
    /// This and `sh` (when given) into the scratch buffer, `kernel(x)`, and
    /// the result back into this.
    _combine(sh, kernel, x) {
        const s = _shimScratch();
        _sh3Put(s, 0, this);
        if (sh) _sh3Put(s, 27, sh);
        kernel(x);
        _sh3Take(s, 0, this);
        return this;
    }
    add(sh) { return this._combine(sh, shimSh3Add); }
    addScaledSH(sh, s) { return this._combine(sh, shimSh3AddScaled, s); }
    scale(s) { return this._combine(null, shimSh3Scale, s); }
    lerp(sh, alpha) { return this._combine(sh, shimSh3Lerp, alpha); }
    equals(sh) {
        const s = _shimScratch();
        _sh3Put(s, 0, this);
        _sh3Put(s, 27, sh);
        return shimSh3Equals();
    }
    copy(sh) { return this.set(sh.coefficients); }
    clone() { return new this.constructor().copy(this); }
    fromArray(array, offset = 0) {
        for (let i = 0; i < 9; i++) {
            const c = this.coefficients[i];
            c.x = array[offset + i * 3];
            c.y = array[offset + i * 3 + 1];
            c.z = array[offset + i * 3 + 2];
        }
        return this;
    }
    toArray(array = [], offset = 0) {
        for (let i = 0; i < 9; i++) {
            const c = this.coefficients[i];
            array[offset + i * 3] = c.x;
            array[offset + i * 3 + 1] = c.y;
            array[offset + i * 3 + 2] = c.z;
        }
        return array;
    }
    static getBasisAt(normal, shBasis) {
        const s = _shimScratch();
        _v3Put(s, 0, normal);
        shimSh3BasisAt();
        for (let i = 0; i < 9; i++) shBasis[i] = s[i];
    }
}
/// A SphericalHarmonics3's 27 numbers into / out of scratch slots `at`...
function _sh3Put(s, at, sh) {
    for (let i = 0; i < 9; i++) {
        const c = sh.coefficients[i];
        s[at + i * 3] = c.x;
        s[at + i * 3 + 1] = c.y;
        s[at + i * 3 + 2] = c.z;
    }
}
function _sh3Take(s, at, sh) {
    for (let i = 0; i < 9; i++) {
        const c = sh.coefficients[i];
        c.x = s[at + i * 3];
        c.y = s[at + i * 3 + 1];
        c.z = s[at + i * 3 + 2];
    }
}
export class Uniform { constructor(value) { this.value = value; } clone() { return new Uniform(this.value?.clone ? this.value.clone() : this.value); } }
export class UniformsGroup { constructor() { this.uniforms = []; this.name = ''; } add(u) { this.uniforms.push(u); return this; } setName(n) { this.name = n; return this; } }
export const UniformsLib = { common: {}, lights: {}, points: {}, sprite: {}, shadowmap: {}, fog: {} };
export const UniformsUtils = { clone(uniforms) { const out = {}; for (const k of Object.keys(uniforms)) out[k] = new Uniform(uniforms[k].value); return out; }, merge(list) { const out = {}; for (const u of list) Object.assign(out, u); return out; } }; // glue: marshal
export const ShaderChunk = {};
export const ShaderLib = { common: { uniforms: {}, vertexShader: '', fragmentShader: '' }, basic: { uniforms: {}, vertexShader: '', fragmentShader: '' }, lambert: { uniforms: {}, vertexShader: '', fragmentShader: '' }, phong: { uniforms: {}, vertexShader: '', fragmentShader: '' }, standard: { uniforms: {}, vertexShader: '', fragmentShader: '' }, physical: { uniforms: {}, vertexShader: '', fragmentShader: '' }, points: { uniforms: {}, vertexShader: '', fragmentShader: '' } };
export const ImageUtils = { getDataURL(_img) { return ''; }, sRGBToLinear(img) { return img; } };
export const DataUtils = { fromHalfFloat: (v) => v, toHalfFloat: (v) => v };
// three.js r165 ShapeUtils over Rust (`curves::shapes::shape_utils` and its
// exact Earcut port).
export const ShapeUtils = {
    area(contour) { return shapeUtilsArea(_flat2(contour)); },
    isClockWise(pts) { return ShapeUtils.area(pts) < 0; },
    triangulateShape(contour, holes = []) {
        const lengths = new Uint32Array(holes.map((h) => h.length)); // glue: marshal
        const r = shapeUtilsTriangulate(_flat2(contour), _flat2(holes.flat()), lengths);
        // three.js drops a repeated closing point from the caller's arrays.
        const lists = [contour, ...holes];
        for (const i of shapeUtilsTrimmed(r, lists.length)) lists[i].pop(); // glue: marshal
        const faces = [];
        for (let i = holes.length + 1; i < r.length; i += 3) faces.push([r[i], r[i + 1], r[i + 2]]);
        return faces;
    },
};
// (MathUtils + ColorManagement already declared above; not re-declared here.)
// PropertyBinding / PropertyMixer / AnimationAction defined with AnimationMixer above.
export class AudioContext { static getContext() { if (!this._ctx && typeof window !== 'undefined' && window.AudioContext) this._ctx = new (window.AudioContext || window.webkitAudioContext)(); return this._ctx; } static setContext(c) { this._ctx = c; } }
export class AudioAnalyser { constructor(audio, fftSize = 2048) { this.analyser = AudioContext.getContext()?.createAnalyser?.(); this.data = new Uint8Array(fftSize / 2); } getFrequencyData() { this.analyser?.getByteFrequencyData?.(this.data); return this.data; } getAverageFrequency() { return shimAverage(this.data); } }
export class PositionalAudio extends Audio { constructor(listener) { super(listener); this.panner = AudioContext.getContext()?.createPanner?.(); } setRefDistance() {} setRolloffFactor() {} setDistanceModel() {} setMaxDistance() {} setDirectionalCone() {} }
export class PMREMGenerator {
    constructor(renderer) {
        this.renderer = renderer;
        this._w = new WebPmremGenerator();
    }
    fromScene(scene, _sigma = 0, near = 0.1, far = 100, size = 256) {
        // three.js r16x passes `{ size, position }` as the fourth-onward options
        size = shimPmremSceneSize(Number(size?.size ?? size));
        // The room every three.js app lights with, built exactly in wasm (HDR,
        // ray-cast) rather than rasterised through a cube camera.
        if (scene?.isRoomEnvironment && typeof WebPmremGenerator.roomEnvironment === 'function') {
            const texOut = Object.create(CubeTexture.prototype);
            texOut._w = WebPmremGenerator.roomEnvironment(size);
            return { texture: texOut, dispose() {} };
        }
        const rt = new WebGLCubeRenderTarget(size);
        const cubeCam = new CubeCamera(near, far, rt);
        if (this.renderer) cubeCam.update(this.renderer, scene);
        return this.fromCubemap(rt.texture);
    }
    fromEquirectangular(tex, _renderTarget = null) {
        const img = tex?.image?.data || tex?.image;
        const [w, h, size] = shimPmremEquirectPlan(
            tex?.image?.width || tex?.source?.data?.width, tex?.image?.height || tex?.source?.data?.height);
        const data = Array.from((img instanceof Uint8Array ? img : img?.data) ?? []);
        const out_w = WebPmremGenerator.fromEquirectangular(data, w, h, size);
        const texOut = Object.create(CubeTexture.prototype);
        texOut._w = out_w;
        return { texture: texOut };
    }
    fromCubemap(cubeMap, _renderTarget = null) {
        const src = cubeMap._w;
        if (!src) {
            const fallback = Object.create(CubeTexture.prototype);
            return { texture: fallback };
        }
        const size = src.size ?? 256;
        const out_w = WebPmremGenerator.fromCubemap(src, size);
        const texOut = Object.create(CubeTexture.prototype);
        texOut._w = out_w;
        return { texture: texOut };
    }
    dispose() {}
}

// ============================================================================
//   `examples/jsm` add-ons commonly imported from `three/examples/jsm/...`.
//   These are NOT in the core three.js bundle but real apps use them widely.
// ============================================================================

// ---- Math add-ons ----

// Oriented Bounding Box: three.js r165 `examples/jsm/math/OBB.js`, computed in
// Rust (`Obb` in src/three_shim/bounds.rs), packed as the Box3 glue above.
export class OBB {
    constructor( center = new Vector3(), halfSize = new Vector3(), rotation = new Matrix3() ) {
        this.center = center;
        this.halfSize = halfSize;
        this.rotation = rotation;
    }
    set( center, halfSize, rotation ) {
        this.center = center;
        this.halfSize = halfSize;
        this.rotation = rotation;
        return this;
    }
    copy( obb ) {
        this.center.copy( obb.center );
        this.halfSize.copy( obb.halfSize );
        this.rotation.copy( obb.rotation );
        return this;
    }
    clone() {
        return new this.constructor().copy( this );
    }
    getSize( result ) {
        const s = _shimScratch();
        _bObb( s, 0, this );
        shimObbGetSize();
        return _bGetV3( s, _B_OUT, result );
    }
    clampPoint( point, result ) {
        const s = _shimScratch();
        _bObb( s, 0, this );
        _bV3( s, 15, point );
        shimObbClampPoint();
        return _bGetV3( s, _B_OUT, result );
    }
    containsPoint( point ) {
        const s = _shimScratch();
        _bObb( s, 0, this );
        _bV3( s, 15, point );
        return shimObbContainsPoint();
    }
    intersectsBox3( box3 ) {
        const s = _shimScratch();
        _bObb( s, 0, this );
        _bBox3( s, 15, box3 );
        return shimObbIntersectsBox3();
    }
    intersectsSphere( sphere ) {
        const s = _shimScratch();
        _bObb( s, 0, this );
        _bV3N( s, 15, sphere.center, sphere.radius );
        return shimObbIntersectsSphere();
    }
    intersectsOBB( obb, epsilon = Number.EPSILON ) {
        const s = _shimScratch();
        _bObb( s, 0, this );
        _bObb( s, 15, obb );
        s[ 30 ] = epsilon;
        return shimObbIntersectsObb();
    }
    intersectsPlane( plane ) {
        const s = _shimScratch();
        _bObb( s, 0, this );
        _bV3N( s, 15, plane.normal, plane.constant );
        return shimObbIntersectsPlane();
    }
    intersectRay( ray, result ) {
        const s = _shimScratch();
        _bObb( s, 0, this );
        _bV3V3( s, 15, ray.origin, ray.direction );
        return shimObbIntersectRay() ? _bGetV3( s, _B_OUT, result ) : null;
    }
    intersectsRay( ray ) {
        const s = _shimScratch();
        _bObb( s, 0, this );
        _bV3V3( s, 15, ray.origin, ray.direction );
        return shimObbIntersectsRay();
    }
    fromBox3( box3 ) {
        const s = _shimScratch();
        _bBox3( s, 0, box3 );
        shimObbFromBox3();
        return _bGetObb( s, 0, this );
    }
    equals( obb ) {
        return obb.center.equals( this.center ) &&
            obb.halfSize.equals( this.halfSize ) &&
            obb.rotation.equals( this.rotation );
    }
    applyMatrix4( matrix ) {
        const s = _shimScratch();
        _bObb( s, 0, this );
        _bMat( s, 15, matrix );
        shimObbApplyMatrix4();
        return _bGetObb( s, 0, this );
    }
}

// Math Capsule. Mirrors three.js's `examples/jsm/math/Capsule.js` — a swept
// sphere defined by two endpoints + radius. Used for character/physics collision.
export class Capsule {
    constructor(start = new Vector3(0, 0, 0), end = new Vector3(0, 1, 0), radius = 1) {
        this.start = start; this.end = end; this.radius = radius;
    }
    clone() { return new Capsule(this.start.clone(), this.end.clone(), this.radius); }
    set(s, e, r) { this.start.copy(s); this.end.copy(e); this.radius = r; return this; }
    copy(c) { this.start.copy(c.start); this.end.copy(c.end); this.radius = c.radius; return this; }
    translate(v) { this.start.add(v); this.end.add(v); return this; }
    getCenter(target = new Vector3()) { return target.addVectors(this.start, this.end).multiplyScalar(0.5); }
}

// 3D Perlin noise (`examples/jsm/math/ImprovedNoise.js`), computed in Rust
// (`three_shim::misc::improved_noise`). Returns values in roughly [-1, 1].
export class ImprovedNoise {
    noise(x, y, z) { return shimImprovedNoise(x, y, z); }
}

// ---- Geometry add-ons ----

// RoundedBoxGeometry — three.js r165 addon, generated in Rust: a unit
// BoxGeometry with `2·segments + 1` divisions bent onto the rounded box,
// unindexed, with the box's six groups. Like three.js's (which extends
// BoxGeometry) its `type` and `parameters` are the underlying box's.
export class RoundedBoxGeometry extends BufferGeometry {
    constructor(width = 1, height = 1, depth = 1, segments = 2, radius = 0.1) {
        super();
        const s = shimGeomRoundedBoxDivisions(segments);
        this.type = 'BoxGeometry';
        this.parameters = { width: 1, height: 1, depth: 1, widthSegments: s, heightSegments: s, depthSegments: s };
        _fillFromWasm(this, WebGeometry.roundedBox(width, height, depth, shimGeomRoundedBoxSegments(segments), radius));
    }
}

// TeapotGeometry — three.js r165 addon: Newell's teapot patches tessellated
// in Rust, same options and defaults.
export class TeapotGeometry extends BufferGeometry {
    constructor(size = 50, segments = 10, bottom = true, lid = true, body = true, fitLid = true, blinn = true) {
        super();
        _fillFromWasm(this, WebGeometry.teapot(size, segments, !!bottom, !!lid, !!body, !!fitLid, !!blinn));
    }
}

// ParametricGeometries — curated collection that wraps ParametricGeometry
// with built-in surface formulas, computed in Rust: klein, mobius, plane.
/// A Vector3 from scratch slots 0..3.
function _v3FromScratch(target) {
    const s = _shimScratch();
    target.set(s[0], s[1], s[2]);
}
export const ParametricGeometries = {
    klein(u, v, target) { shimGeomKlein(u, v); _v3FromScratch(target); },
    mobius(u, t, target) { shimGeomMobius(u, t); _v3FromScratch(target); },
    plane(width, height) { return (u, v, target) => { shimGeomPlane(width, height, u, v); _v3FromScratch(target); }; },
    KleinGeometry: class extends ParametricGeometry { constructor(slices = 25, stacks = 25) { super(ParametricGeometries.klein, slices, stacks); this.type = 'KleinGeometry'; } },
    MobiusGeometry: class extends ParametricGeometry { constructor(slices = 25, stacks = 25) { super(ParametricGeometries.mobius, slices, stacks); this.type = 'MobiusGeometry'; } },
};

// ---- Thick lines (`examples/jsm/lines/...`) ----

// LineMaterial — three.js's wide-line material. Drawn as triangle quads.
// We approximate by ignoring linewidth (always 1px) and falling back to
// the standard solid-line shader path. Color and dashed params honored.
export class LineMaterial extends LineBasicMaterial {
    constructor(opts = {}) {
        super(opts);
        this.linewidth = opts.linewidth ?? 1;
        this.resolution = opts.resolution || new Vector2(800, 600);
        this.dashed = !!opts.dashed;
        this.dashSize = opts.dashSize ?? 1;
        this.gapSize = opts.gapSize ?? 1;
        this.dashScale = opts.dashScale ?? 1;
        this.worldUnits = !!opts.worldUnits;
        if (this.dashed) this._isLineDashed = true;
    }
}

// LineGeometry / LineSegmentsGeometry — store a flat list of position pairs
// and emit a regular BufferGeometry that `LineSegments` can render.
export class LineSegmentsGeometry extends BufferGeometry {
    constructor() {
        super();
        this.type = 'LineSegmentsGeometry';
    }
    setPositions(arr) {
        // arr is [x0,y0,z0, x1,y1,z1, ...] of paired endpoints.
        this.setAttribute('position', new BufferAttribute(arr instanceof Float32Array ? arr : new Float32Array(arr), 3));
        return this;
    }
    setColors(arr) {
        this.setAttribute('color', new BufferAttribute(arr instanceof Float32Array ? arr : new Float32Array(arr), 3));
        return this;
    }
    fromMesh(mesh) {
        const geom = mesh.geometry;
        const pos = geom.attributes?.position;
        if (pos) this.setPositions(_attrPacked(pos));
        return this;
    }
    fromEdgesGeometry(eg) { return this.fromMesh({ geometry: eg }); }
    fromWireframeGeometry(wg) { return this.fromMesh({ geometry: wg }); }
}
export class LineGeometry extends LineSegmentsGeometry {
    constructor() { super(); this.type = 'LineGeometry'; }
    setPositions(arr) {
        // LineGeometry stores a STRIP — paired segments from Rust.
        return super.setPositions(shimGeomStripToSegments(arr instanceof Float32Array ? arr : new Float32Array(arr)));
    }
}

// Line2 / LineSegments2 — bullets-and-quads thick-line objects. We render
// as standard LineSegments at 1px (linewidth in screen pixels would require
// a custom triangle-quad shader). API-compatible for the common case.
export class LineSegments2 extends LineSegments {
    constructor(geometry = new LineSegmentsGeometry(), material = new LineMaterial()) {
        super(geometry, material);
        this.type = 'LineSegments2';
    }
}
export class Line2 extends LineSegments2 {
    constructor(geometry = new LineGeometry(), material = new LineMaterial()) {
        super(geometry, material);
        this.type = 'Line2';
    }
}
// Wireframe — Line-based variant of WireframeGeometry that uses LineMaterial.
export class Wireframe extends LineSegments2 {
    constructor(geometry = new LineSegmentsGeometry(), material = new LineMaterial()) {
        super(geometry, material);
        this.type = 'Wireframe';
    }
}

// ---- Utility namespaces (`examples/jsm/utils/...`) ----

/// An attribute's own elements, packed: an interleaved one's components
/// rather than the whole shared buffer (three.js reads those with
/// `getComponent`).
function _attrRaw(a) {
    return a.isInterleavedBufferAttribute ? new a.array.constructor(a._deinterleaved()) : a.array;
}
/// A geometry's index for merging: its own, the wasm geometry's, or none.
function _mergeIndex(g) {
    return g.index?.array || g._w?.index;
}
// BufferGeometryUtils. We support the most common operations: merge,
// flatten, compute tangents (stubbed).
export const BufferGeometryUtils = {
    mergeGeometries(geoms, _useGroups = false) {
        // Positions end to end, normals and uvs alongside (zeros where a
        // geometry has none), one index offset per geometry — in Rust.
        // Packed views, so interleaved attributes merge too.
        const list = geoms.filter((g) => g.attributes?.position); // glue: marshal
        const [positions, normals, uvs, indices] = shimGeomMerge(
            list.map((g) => _attrPacked(g.attributes.position)), // glue: marshal
            list.map((g) => _attrPacked(g.attributes.normal)), // glue: marshal
            list.map((g) => _attrPacked(g.attributes.uv)), // glue: marshal
            list.map((g) => _mergeIndex(g))); // glue: marshal
        const out = new BufferGeometry();
        out.setAttribute('position', new BufferAttribute(positions, 3));
        out.setAttribute('normal',   new BufferAttribute(normals, 3));
        out.setAttribute('uv',       new BufferAttribute(uvs, 2));
        out.setIndex(Array.from(indices));
        return out;
    },
    mergeAttributes(attrs) {
        const out = new attrs[0].array.constructor(shimGeomConcat(attrs.map((a) => _attrRaw(a)))); // glue: marshal
        const result = new BufferAttribute(out, attrs[0].itemSize);
        result.normalized = !!attrs[0].normalized;
        return result;
    },
    /// three.js r165: one `InterleavedBuffer` holding all of `attributes`
    /// (same array type), returned as an `InterleavedBufferAttribute` each.
    interleaveAttributes(attributes) {
        if (!attributes.length) return [];
        if (new Set(attributes.map((a) => a.array.constructor)).size > 1) { // glue: marshal
            console.error('AttributeBuffers of different types cannot be interleaved');
            return null;
        }
        // An offset per attribute, the stride, then the buffer.
        const r = shimGeomInterleave(attributes.map((a) => _attrRaw(a)), Uint32Array.from(attributes, (a) => a.itemSize)); // glue: marshal
        const buffer = new InterleavedBuffer(new attributes[0].array.constructor(r.subarray(attributes.length + 1)), r[attributes.length]);
        return attributes.map((a, i) => new InterleavedBufferAttribute(buffer, a.itemSize, r[i], a.normalized)); // glue: marshal
    },
    /// three.js r165: a plain copy of an interleaved attribute.
    deinterleaveAttribute(attribute) {
        const out = attribute.clone();
        if (attribute.data?.isInstancedInterleavedBuffer) {
            const inst = new InstancedBufferAttribute(out.array, out.itemSize, out.normalized, attribute.data.meshPerAttribute);
            inst.normalized = out.normalized;
            return inst;
        }
        return out;
    },
    /// three.js r165: replace every interleaved attribute of `geometry`
    /// (and morph target) with a plain one.
    deinterleaveGeometry(geometry) {
        const map = new Map();
        const swap = (attr) => {
            if (!attr?.isInterleavedBufferAttribute) return attr;
            if (!map.has(attr)) map.set(attr, this.deinterleaveAttribute(attr));
            return map.get(attr);
        };
        for (const key of Object.keys(geometry.attributes)) geometry.setAttribute(key, swap(geometry.attributes[key])); // glue: marshal
        const morph = geometry.morphAttributes ?? {};
        const changed = Object.values(morph).flat().some((a) => a?.isInterleavedBufferAttribute); // glue: marshal
        for (const key of Object.keys(morph)) morph[key] = morph[key].map(swap);
        if (changed) geometry.morphAttributes = morph;
    },
    mergeBufferGeometries(geoms, useGroups) { return this.mergeGeometries(geoms, useGroups); },
    mergeBufferAttributes(attrs) { return this.mergeAttributes(attrs); },
    computeTangents(geom) { return geom; },
    estimateBytesUsed(geom) {
        // three.js: itemSize × count × element size, so an interleaved
        // attribute counts its own share of the buffer.
        const attrs = Object.values(geom.attributes || {});
        return shimGeomEstimateBytes(Float64Array.from(attrs, (a) => a.count), Float64Array.from(attrs, (a) => a.itemSize),
            Float64Array.from(attrs, (a) => a.array.BYTES_PER_ELEMENT), Float64Array.from(attrs, (a) => a.array.byteLength),
            Uint8Array.from(attrs, (a) => !!a.isInterleavedBufferAttribute), geom.index?.array?.byteLength ?? 0);
    },
    toCreasedNormals(geom) { geom.computeVertexNormals?.(); return geom; },
    toTrianglesDrawMode(geom) { return geom; },
};

// SceneUtils — clone/detach helpers. We expose the common subset.
export const SceneUtils = {
    createMeshesFromInstancedMesh(_im) { return new Group(); },
    createMeshesFromMultiMaterialMesh(mesh) { return [mesh]; },
    sortInstancedMesh(_im, _cmp) {},
    cloneMaterials(materials) { return materials.map((m) => _cloneMaterial(m)); }, // glue: marshal
};

function _cloneMaterial(m) {
    return m.clone?.() || m;
}

// SkeletonUtils — bone-tree clone for sharing skeletons.
export const SkeletonUtils = {
    clone(source) {
        const cloneLookup = new Map();
        const clonedRoot = _cloneObject(source, cloneLookup);
        return clonedRoot;
    },
    retargetClip(_target, _source, clip) { return clip; },
    retarget(_target, _source) {},
};
function _cloneObject(obj, lookup) {
    let copy;
    if (obj instanceof Mesh) copy = new Mesh(obj.geometry, obj.material);
    else if (obj instanceof Group) copy = new Group();
    else copy = new Object3D();
    copy.name = obj.name;
    if (obj.position) copy.position?.copy?.(obj.position);
    if (obj.rotation) copy.rotation?.copy?.(obj.rotation);
    if (obj.scale)    copy.scale?.copy?.(obj.scale);
    lookup.set(obj, copy);
    for (const c of (obj.children || obj._children || [])) {
        const cc = _cloneObject(c, lookup);
        if (copy.add) copy.add(cc);
    }
    return copy;
}

// RoomEnvironment — three.js's neutral studio room, used as
// `scene.environment = pmrem.fromScene(new RoomEnvironment()).texture`. That
// call is what matters, and PMREMGenerator.fromScene answers it with the exact
// room from wasm (`extras::RoomEnvironment`: the boxes, the point light, the
// six emissive panels, in HDR). The scene below is only what renders if the
// room is drawn directly, which nothing does.
export class RoomEnvironment extends Scene {
    constructor() {
        super();
        this.name = 'RoomEnvironment';
        this.isRoomEnvironment = true;
        this.background = new Color(0xbbbbbb);
        this.add(new AmbientLight(0xffffff, 0.4));
        const dl = new DirectionalLight(0xffffff, 0.6);
        dl.position.set(2, 3, 4);
        this.add(dl);
    }
}

// ---- Loaders ----

// MTLLoader — text material library used by OBJLoader. Returns a small
// dictionary of materials keyed by name.
export class MTLLoader extends _Loader {
    load(url, onLoad, _onProgress, onError) {
        new FileLoader(this.manager).load(url, (text) => {
            try { onLoad?.(this.parse(text, this.path)); } catch (e) { onError?.(e); }
        }, undefined, onError);
    }
    parse(text, _path) {
        // The `newmtl` blocks with `Kd`, `Ks`, `Ns`, `d` and `map_Kd`, parsed in Rust.
        const materials = {};
        for (const m of shimParseMtl(text)) materials[m.name] = m;
        return {
            materials,
            preload() { return this; },
            getAsArray() { return Object.values(materials); },
            create(name) {
                const m = materials[name];
                if (!m) return new MeshStandardMaterial();
                const out = new MeshStandardMaterial({ color: m.color, opacity: m.opacity ?? 1, transparent: (m.opacity ?? 1) < 1 });
                if (m.mapKd) {
                    new TextureLoader().load(m.mapKd, (tex) => { out.map = tex; });
                }
                return out;
            },
        };
    }
}

// ---- Exporters ----
// three.js r165's OBJExporter / STLExporter / PLYExporter / GLTFExporter,
// written in Rust (`WebSceneExporter`, over `src/exporters` and
// `src/loaders/gltf_write.rs`). The JS side only walks the scene graph — its
// objects live here — handing each object's geometry, transforms and material
// over in `traverse` order. OBJ, STL and PLY come out byte for byte as
// three.js writes them. threers extension: OBJExporter and PLYExporter take
// `{ polygons: true }` to write a geometry's polygons (`BufferGeometry.polygons`,
// e.g. from `inferQuads` or `subdivide`) as n-gon faces.

/// An object's rotation as `[x, y, z, w]` (its quaternion, which its Euler
/// rotation is kept in step with, as in three.js).
function _exportQuaternion(o) {
    const q = o.quaternion;
    return q ? [q.x, q.y, q.z, q.w] : new Quaternion().toArray();
}
/// An object's world matrix as three.js's `updateWorldMatrix(true, false)`
/// leaves it, in f64.
function _exportWorldMatrix(o) {
    if (typeof o.updateWorldMatrix === 'function') {
        o.updateWorldMatrix(true, false);
        return o.matrixWorld.elements;
    }
    return new Matrix4().elements;
}
function _exportKind(o) {
    if (o instanceof LineLoop) return 'lineLoop';
    if (o instanceof LineSegments) return 'lineSegments';
    if (o instanceof Line) return 'line';
    if (o instanceof Points || o._isPoints) return 'points';
    if (o.isMesh === true || o instanceof Mesh) return 'mesh';
    return 'node';
}
/// Feed `root` and its descendants (all of them, or the visible ones) to a
/// `WebSceneExporter`. `skipRoot` hands over only the children — a Scene, which
/// glTF writes as `scenes[0]` rather than as a node.
function _exportScene(roots, options) {
    const visibleOnly = !!options?.visibleOnly, skipRoot = !!options?.skipRoot;
    const ex = new WebSceneExporter();
    const materials = new Map();
    const material = (m) => {
        if (!m) return -1;
        if (materials.has(m)) return materials.get(m);
        const kind = (m instanceof MeshStandardMaterial || m instanceof MeshPhysicalMaterial) ? 'standard'
            : m instanceof MeshBasicMaterial ? 'basic' : 'other';
        const c = m.color ?? { r: 1, g: 1, b: 1 };
        const e = m.emissive ?? { r: 0, g: 0, b: 0 };
        const id = ex.addMaterial(kind, String(m.name ?? ''), new Float32Array([c.r, c.g, c.b]),
            m.opacity ?? 1, !!m.transparent, m.metalness ?? 0, m.roughness ?? 1,
            new Float32Array([e.r, e.g, e.b]), m.side ?? 0, m.alphaTest ?? 0);
        materials.set(m, id);
        return id;
    };
    const visit = (o, parent) => {
        if (visibleOnly && o.visible === false) return;
        const kind = _exportKind(o);
        const p = o.position ?? { x: 0, y: 0, z: 0 };
        const q = _exportQuaternion(o);
        const s = o.scale ?? { x: 1, y: 1, z: 1 };
        const index = ex.addObject(parent, String(o.name ?? ''), kind,
            new Float64Array([p.x, p.y, p.z]), new Float64Array(q),
            new Float64Array([s.x, s.y, s.z]), new Float64Array(_exportWorldMatrix(o)));
        if (kind !== 'node') {
            const g = o.geometry;
            if (g?._isUserGeometry || !g?._w) {
                const w = g?.attributes?.position && typeof g._syncWasmFromJs === 'function'
                    ? g._syncWasmFromJs() : new WebBufferGeometry();
                ex.setBufferGeometry(index, w);
            } else if (g._w instanceof WebGeometry) {
                ex.setGeometry(index, g._w);
            } else if (g._w instanceof WebBufferGeometry) {
                ex.setBufferGeometry(index, g._w);
            }
            const m = material(Array.isArray(o.material) ? o.material[0] : o.material);
            if (m >= 0) ex.setMaterial(index, m);
        }
        for (const c of o.children ?? []) visit(c, index);
    };
    for (const r of roots) {
        if (skipRoot) for (const c of r.children ?? []) visit(c, -1);
        else visit(r, -1);
    }
    return ex;
}
export class OBJExporter {
    parse(object, options = {}) {
        const ex = _exportScene([object]);
        try { return ex.obj(!!options?.polygons); } finally { ex.free(); }
    }
}
export class STLExporter {
    parse(scene, options = {}) {
        const ex = _exportScene([scene]);
        try {
            if (options?.binary === true) return new DataView(new Uint8Array(ex.stlBinary()).buffer);
            return ex.stlAscii();
        } finally { ex.free(); }
    }
}
export class PLYExporter {
    parse(object, onDone, options = {}) {
        const o = { binary: false, excludeAttributes: [], littleEndian: false, ...options };
        const ex = _exportScene([object]);
        let result = null;
        try {
            const bytes = ex.ply(!!o.binary, !!o.littleEndian, o.excludeAttributes.map(String), !!o.polygons);
            if (bytes === undefined) {
                console.error('PLYExporter: Failed to generate a valid PLY file with triangle indices because the ' +
                    'number of indices is not divisible by 3.');
                return null;
            }
            result = o.binary ? new Uint8Array(bytes).buffer : new TextDecoder().decode(bytes);
        } finally { ex.free(); }
        if (typeof onDone === 'function') {
            const later = typeof requestAnimationFrame === 'function' ? requestAnimationFrame : (f) => setTimeout(f, 0);
            later(() => onDone(result));
        }
        return result;
    }
}
// three.js `EXRExporter` (examples/jsm/exporters/EXRExporter.js): `parse(renderer,
// renderTarget, options)` (a Promise, as three.js's is for WebGPU) or
// `parse(dataTexture, options)`, to the bytes of an OpenEXR file. `type` HalfFloatType
// (the default) or FloatType; `compression` NO_COMPRESSION, ZIPS_COMPRESSION or
// ZIP_COMPRESSION (the default). threers's own options: `colorSpace: 'acescg'` converts
// the linear sRGB to ACEScg and records its primaries; `layers: { name: renderTarget }`
// adds render passes as `name.R` … channels, converted too unless named in `dataLayers`
// (a layer may also be a `Uint16Array` of half floats or a `Float32Array` already read
// back, RGBA from the top row).
export const NO_COMPRESSION = 0;
export const ZIPS_COMPRESSION = 2;
export const ZIP_COMPRESSION = 3;
/// A layer's pixels: a render target read back, or pixels already read back
/// (RGBA, top row first, the main target's size).
function _exrLayerPixels(renderer, rt) {
    return ArrayBuffer.isView(rt) ? rt : renderer.readRenderTargetPixels(rt, 0, 0, rt.width, rt.height);
}
export class EXRExporter {
    parse(arg1, arg2, arg3) {
        if (arg1 instanceof DataTexture || arg1?.isDataTexture) return this._parseTexture(arg1, arg2 || {});
        return this._parseTarget(arg1, arg2, arg3 || {});
    }
    _options(o) {
        return [o.type === FloatType, o.compression ?? ZIP_COMPRESSION, o.colorSpace === 'acescg'];
    }
    _parseTexture(texture, options) {
        const { width, height, data } = texture.image;
        if (!(data instanceof Float32Array || data instanceof Uint16Array)) {
            throw new Error('EXRExporter.parse: a DataTexture of FloatType or HalfFloatType');
        }
        const [full, compression, aces] = this._options(options);
        return encodeExr(width, height, [''], new Uint8Array([1]), [data], full, compression, aces, true);
    }
    async _parseTarget(renderer, target, options) {
        const entries = [['', target], ...Object.entries(options.layers || {})];
        const data = await Promise.all(entries.map(([, rt]) => _exrLayerPixels(renderer, rt))); // glue: marshal
        const dataLayers = new Set(options.dataLayers || []);
        const color = Uint8Array.from(entries, ([name]) => !dataLayers.has(name));
        const [full, compression, aces] = this._options(options);
        return encodeExr(target.width, target.height, entries.map(([name]) => name), color, data, // glue: marshal
            full, compression, aces, false);
    }
}
/// `[scenes, everything else]`.
function _splitScenes(inputs) {
    const scenes = [], others = [];
    for (const i of inputs) (i instanceof Scene ? scenes : others).push(i);
    return [scenes, others];
}
export class GLTFExporter {
    constructor() { this.pluginCallbacks = []; }
    register(callback) { this.pluginCallbacks.push(callback); return this; }
    unregister(callback) {
        const i = this.pluginCallbacks.indexOf(callback);
        if (i !== -1) this.pluginCallbacks.splice(i, 1);
        return this;
    }
    /// `parse(input, onDone, onError, options)`: `input` an object, a Scene or
    /// an array of them; `options.binary` gives a GLB `ArrayBuffer`, otherwise
    /// the glTF JSON object with its buffer inline. Honours `trs` and
    /// `onlyVisible` (default true).
    parse(input, onDone, onError, options = {}) {
        const o = { binary: false, trs: false, onlyVisible: true, ...options };
        try {
            const inputs = Array.isArray(input) ? input : [input];
            const [scenes, others] = _splitScenes(inputs);
            // three.js writes one scene; objects outside a Scene go into an "AuxScene".
            const ex = scenes.length
                ? _exportScene(scenes.slice(0, 1), { visibleOnly: o.onlyVisible, skipRoot: true })
                : _exportScene(others, { visibleOnly: o.onlyVisible });
            const name = scenes.length ? (scenes[0].name || undefined) : 'AuxScene';
            let result;
            try {
                result = o.binary ? new Uint8Array(ex.glb(!!o.trs, name)).buffer : JSON.parse(ex.gltf(!!o.trs, name));
            } finally { ex.free(); }
            onDone?.(result);
            return result;
        } catch (e) {
            if (typeof onError === 'function') { onError(e); return undefined; }
            throw e;
        }
    }
    parseAsync(input, options) {
        return new Promise((resolve, reject) => this.parse(input, resolve, reject, options));
    }
}

// ---- Surface objects (`examples/jsm/objects/...`) ----
// These typically require render-to-texture for proper effects. We expose
// constructable wrappers that render the supplied geometry with a basic
// material so they don't crash imports.
// Refractor / Water — see real implementations below (they extend Reflector's
// mirror-RT pipeline). Stubs removed; the actual classes live next to Reflector.
// Real Sky. Atmospheric scattering shader via the Preetham model (MAT_SKY in
// our WGSL). Matches three.js's `examples/jsm/objects/Sky.js`.
class _SkyMaterialWrapper {
    constructor() {
        this._w = WebMaterial.sky(0, 1, 0, 10, 3, 0.005, 0.7);
        this._w.setSide(1); // BackSide — inside the dome.
        const sunPosition = new Vector3(0, 1, 0);
        const self = this;
        const sync = () => self.updateUniforms();
        const origSet = sunPosition.set.bind(sunPosition);
        sunPosition.set = (x, y, z) => { origSet(x, y, z); sync(); return sunPosition; };
        const origCopy = sunPosition.copy.bind(sunPosition);
        sunPosition.copy = (v) => { origCopy(v); sync(); return sunPosition; };
        this.uniforms = {
            turbidity: { value: 10 },
            rayleigh: { value: 3 },
            mieCoefficient: { value: 0.005 },
            mieDirectionalG: { value: 0.7 },
            sunPosition: { value: sunPosition },
            up: { value: new Vector3(0, 1, 0) },
        };
        _initMaterialBase(this, { side: 1, depthWrite: false });
    }
    // When the user mutates uniforms.sunPosition.value or similar, three.js
    // re-uploads to the GPU. Mirror this by re-creating the wasm material
    // whenever the user calls .updateUniforms().
    updateUniforms() {
        const sp = this.uniforms.sunPosition.value;
        this._w = WebMaterial.sky(sp.x, sp.y, sp.z,
            this.uniforms.turbidity.value,
            this.uniforms.rayleigh.value,
            this.uniforms.mieCoefficient.value,
            this.uniforms.mieDirectionalG.value);
        this._w.setSide(1);
    }
}
export class Sky extends Mesh {
    constructor() {
        // Unit box — matches three.js Sky (BackSide dome); user scales to ~450000.
        const g = new BoxGeometry(1, 1, 1);
        super(g, new _SkyMaterialWrapper());
        this.type = 'Sky';
        this.frustumCulled = false;
        this.renderOrder = -Infinity;
    }
}

// Reflector — mirror surface. Reflects the main camera across the reflector's
// plane each frame, renders the scene to a render target from that virtual
// camera, then projectively samples the RT in its fragment shader. The
// fragment math matches three.js Reflector.js exactly (scaleBias * P_v * V_v
// * world_pos → projUV; perspective-divide → UV sample). Color tints the
// reflection via the same `blendOverlay` semantics — passing 0x7f7f7f leaves
// the sample unchanged.
// Oblique near clip for mirror RT renders (three.js Reflector.js / Lengyel 2007).
function _applyObliqueNearPlane(P, normal, planePoint, viewMatrix, clipBias = 0) {
    const s = _shimScratch();
    s.set(P, 0);
    s.set(viewMatrix.elements, 16);
    s.set([normal.x, normal.y, normal.z, planePoint.x, planePoint.y, planePoint.z], 32);
    shimObliqueNearPlane(clipBias);
    for (let i = 0; i < 16; i++) P[i] = s[i];
    return P;
}

export class Reflector extends Mesh {
    constructor(geometry, options = {}) {
        const colorIn = options.color !== undefined ? new Color(options.color) : new Color(0x7f7f7f);
        const textureWidth  = options.textureWidth  || 512;
        const textureHeight = options.textureHeight || 512;
        // Material placeholder; replaced with the mirror wasm material on first onBeforeRender.
        super(geometry, new MeshBasicMaterial({ color: 0xffffff }));
        this.isReflector = true;
        this.type = 'Reflector';
        this._reflectorColor = colorIn;
        this._reflectorOptions = { textureWidth, textureHeight };
        this._mirrorRT = null;
        this._mirrorMaterialW = null;
        this._virtualCam = null;
    }
    /// The mirror material, once made: what the node is drawn with.
    _wasmMaterialOverride() { return this._mirrorMaterialW ?? null; }
    _mirrorSetup(renderer, camera) {
        if (!this._mirrorRT) {
            this._mirrorRT = new WebRenderTarget(renderer._w, this._reflectorOptions.textureWidth, this._reflectorOptions.textureHeight);
            const tex = renderer._w.renderTargetTexture(this._mirrorRT);
            const c = this._reflectorColor;
            this._mirrorMaterialW = WebMaterial.mirror(c.r, c.g, c.b);
            this._mirrorMaterialW.setMap(tex);
            this._dirty(_D_MATERIAL);
        }
        // Same parameters as the main camera, so the projective UV in the
        // shader lines up with the RT contents.
        if (!this._virtualCam) this._virtualCam = new PerspectiveCamera(50, camera.aspect || 1, 0.1, 2000);
        this._virtualCam._w.copyProjection(camera._w);
        this._virtualCam.far = camera.far;
    }
    /// Texture matrix (scaleBias · P · V · matrixWorld) for the mirror
    /// material, then the scene drawn into the RT from the virtual camera with
    /// this surface hidden.
    _mirrorRender(renderer, scene, normal, planePoint, oblique) {
        const P_arr = Array.from(this._virtualCam._w.projectionMatrix());
        const V = new Matrix4().fromArray(Array.from(this._virtualCam._w.viewMatrix()));
        const P = new Matrix4().fromArray(P_arr);
        const bias = new Matrix4().set(
            0.5, 0, 0, 0.5,
            0, 0.5, 0, 0.5,
            0, 0, 0.5, 0.5,
            0, 0, 0, 1
        );
        const M = new Matrix4().multiplyMatrices(bias, P).multiply(V).multiply(this.matrixWorld);
        this._mirrorMaterialW.setTextureMatrix(M.elements);
        // `setTextureMatrix` gave the wasm material a new state: re-send it.
        this._dirty(_D_MATERIAL);
        if (oblique) {
            const P_render = P_arr.slice();
            _applyObliqueNearPlane(P_render, normal, planePoint, V, -0.001);
            this._virtualCam._w.setProjectionOverride(P_render);
        }
        const wasVisible = this.visible;
        this.visible = false;
        scene._syncNow();
        renderer._w.setRenderTarget(this._mirrorRT.id);
        renderer._w.render(scene._w, this._virtualCam._w);
        renderer._w.setRenderTarget(0);
        if (oblique) this._virtualCam._w.clearProjectionOverride();
        this.visible = wasVisible;
    }
    /// three.js Reflector.js's virtual camera: the main camera reflected in
    /// the surface's plane (local +Z), looking at the reflected target.
    onBeforeRender(renderer, scene, camera) {
        this._mirrorSetup(renderer, camera);
        this.updateWorldMatrix(true, false);
        camera.updateWorldMatrix(true, false);
        const reflectorPos = new Vector3().setFromMatrixPosition(this.matrixWorld);
        const camPos = new Vector3().setFromMatrixPosition(camera.matrixWorld);
        const rot = new Matrix4().extractRotation(this.matrixWorld);
        const normal = new Vector3(0, 0, 1).applyMatrix4(rot);
        const view = new Vector3().subVectors(reflectorPos, camPos);
        // Facing away: the reflection is not visible.
        if (view.dot(normal) > 0) return;
        view.reflect(normal).negate();
        view.add(reflectorPos);
        const camRot = new Matrix4().extractRotation(camera.matrixWorld);
        const lookAtPosition = new Vector3(0, 0, -1).applyMatrix4(camRot).add(camPos);
        const target = new Vector3().subVectors(reflectorPos, lookAtPosition);
        target.reflect(normal).negate();
        target.add(reflectorPos);
        const vc = this._virtualCam;
        vc.position.copy(view);
        vc.up.set(0, 1, 0).applyMatrix4(camRot);
        vc.up.reflect(normal);
        vc.lookAt(target);
        vc._w.setAspect(camera.aspect || 1);
        vc._sync();
        this._mirrorRender(renderer, scene, normal, reflectorPos, true);
    }
}

// Refractor — like Reflector, but the virtual camera is positioned on the
// FAR side of the surface (where refracted rays land) rather than mirrored.
// Same projective UV machinery; the difference is in the virtual camera math.
// For thin surfaces with low IOR this approximates the view "through" the
// surface — three.js's Refractor uses the same trick.
export class Refractor extends Reflector {
    constructor(geometry, options = {}) {
        super(geometry, options);
        this.type = 'Refractor';
        this._refractorIor = options.ior || 1.5;
    }
    /// The virtual camera is the main camera (the surface is thin): what is
    /// behind the surface, projected onto it.
    onBeforeRender(renderer, scene, camera) {
        this._mirrorSetup(renderer, camera);
        this.updateWorldMatrix(true, false);
        camera.updateWorldMatrix(true, false);
        const vc = this._virtualCam;
        vc.position.setFromMatrixPosition(camera.matrixWorld);
        vc.quaternion.setFromRotationMatrix(new Matrix4().extractRotation(camera.matrixWorld));
        vc._sync();
        this._mirrorRender(renderer, scene, null, null, false);
    }
}

// Water — Reflector with an animated normal-map distortion + a Fresnel-tinted
// water color. Three.js's Water uses Reflector under the hood; ours does the
// same. The waterColor tints the reflection; time-driven distortion isn't
// applied in the current pass (deferred to a follow-up turn — the static
// reflection still produces a recognizable water-surface fixture).
export class Water extends Reflector {
    constructor(geometry, options = {}) {
        const waterOpts = {
            ...options,
            color: options.waterColor !== undefined ? options.waterColor : 0x001e0f,
            textureWidth:  options.textureWidth  || 512,
            textureHeight: options.textureHeight || 512,
        };
        super(geometry, waterOpts);
        this.type = 'Water';
        this.material.uniforms = {
            time:        { value: 0 },
            waterColor:  { value: new Color(waterOpts.color) },
            sunColor:    { value: new Color(options.sunColor || 0xffffff) },
            sunDirection:{ value: options.sunDirection || new Vector3(0.7, 0.7, 0) },
            distortionScale: { value: options.distortionScale || 3.7 },
            size:        { value: options.size || 1.0 },
        };
    }
}

// Lensflare — additive sprite stack at a light position. Render as plain Sprite.
export class Lensflare extends Sprite {
    constructor() { super(new SpriteMaterial({ color: 0xffffff })); this.type = 'Lensflare'; this.elements = []; }
    addElement(_el) { this.elements.push(_el); }
}
Lensflare.LensflareElement = class LensflareElement { constructor(texture, size = 1, distance = 0, color) { this.texture = texture; this.size = size; this.distance = distance; this.color = color || new Color(0xffffff); } };

// ---- VR/AR: three.js `renderer.xr` and `examples/jsm/webxr/...` ----
/// three.js `WebXRManager` over the wasm `WebXr`, which runs the session,
/// the frame loop, both eyes and the copy to the headset. This keeps the
/// three.js objects in step: the camera at the head, controllers and hands
/// at their poses, and their events.
export class WebXRManager {
    constructor(renderer) {
        this._r = renderer;
        this._x = null;
        this.enabled = false;
        this.isPresenting = false;
        this.cameraAutoUpdate = true;
        this._scale = 1;
        this._space = 'local-floor';
        this._inputs = [];
        this._camera = new ArrayCamera([new PerspectiveCamera(), new PerspectiveCamera()]);
    }
    setFramebufferScaleFactor(v) { this._scale = Number(v) || 1; }
    setReferenceSpaceType(t) { this._space = t; }
    getReferenceSpace() { return this._x?.referenceSpace ?? null; }
    getSession() { return this._x?.session ?? null; }
    getEnvironmentBlendMode() { return this._x ? (this._x.mode === 'immersive-ar' ? 'alpha-blend' : 'opaque') : undefined; }
    getFrame() { return this._f ?? null; }
    _input(i) { return this._inputs[i] ??= { ray: _xrGroup(), grip: _xrGroup(), hand: Object.assign(_xrGroup(), { joints: {} }) }; }
    getController(i) { return this._input(i).ray; }
    getControllerGrip(i) { return this._input(i).grip; }
    getHand(i) { return this._input(i).hand; }
    /// The eyes of the last frame, as three.js's `ArrayCamera`.
    getCamera() {
        const d = this._x?.eyeData() ?? new Float32Array(0);
        this._camera.cameras.forEach((c, i) => _xrEye(c, d, i)); // glue: marshal
        return this._camera;
    }
    /// Opens a session (from a click) and presents into it.
    async start(mode = 'immersive-vr', init = {}) {
        const f = [...(init.requiredFeatures ?? []), ...(init.optionalFeatures ?? [])];
        return this._present(await _xr().start(mode, this._r._canvas, this._space, this._scale, f));
    }
    /// three.js `setSession`: presents into a session the page opened.
    async setSession(session) {
        if (!session) return this._x?.end();
        return this._present(await _xr().attach(session, this._r._canvas, this._space, this._scale));
    }
    _present(x) {
        this._x = x;
        this.isPresenting = true;
        const r = this._r;
        x.onEnd(() => {
            this._x = null;
            this.isPresenting = false;
            r.setSize(r._width, r._height, false);
            this.dispatchEvent({ type: 'sessionend' });
            r.setAnimationLoop(r._loop ?? null);
        });
        if (r._raf) cancelAnimationFrame(r._raf);
        r._raf = null;
        x.setAnimationLoop(this._frame(r._loop));
        this.dispatchEvent({ type: 'sessionstart' });
        return x.session;
    }
    /// The app's callback, after the inputs are brought up to date.
    _frame(callback) {
        return (time, frame) => {
            this._f = frame;
            for (const s of this._x.inputs()) _xrPlace(this._input(s.slot), s); // glue: marshal
            for (const [type, slot, data] of this._x.takeEvents()) _xrEvent(this._input(slot), type, data); // glue: marshal
            callback?.(time, frame);
            this._f = null;
        };
    }
    /// `renderer.render` while presenting: the camera to the head, both eyes
    /// drawn under the camera's parent.
    _render(scene, camera) {
        const head = this._x.headMatrix();
        if (head && this.cameraAutoUpdate) new Matrix4().fromArray(head).decompose(camera.position, camera.quaternion, camera.scale);
        const r = this._r;
        r._prepareRender(scene, camera);
        r._stepFur(scene._w, camera);
        r._w.renderXr(scene._w, camera._w, this._x, Float32Array.from(camera.parent?.matrixWorld.elements ?? []));
    }
}
Object.assign(WebXRManager.prototype, EventDispatcherMixin);
/// The wasm session type; only builds with the `xr` feature have it.
function _xr() {
    if (!_optional.WebXr) throw new Error('WebXR: this wasm build has no `xr` feature (XR=1 ./web/build.sh)');
    return _optional.WebXr;
}
function _xrGroup() { const g = new Group(); g.visible = false; return g; }
/// Eye `i` of `eyeData()` (36 numbers an eye: projection, world matrix,
/// viewport) onto one of the `ArrayCamera`'s cameras.
function _xrEye(c, d, i) {
    const eye = d.subarray(36 * i, 36 * i + 36);
    if (eye.length < 36) return;
    c.projectionMatrix.fromArray(eye, 0);
    c.projectionMatrixInverse.copy(c.projectionMatrix).invert();
    c.matrix.fromArray(eye, 16).decompose(c.position, c.quaternion, c.scale);
    c.viewport = new Vector4(...eye.subarray(32, 36));
}
/// An input event to a controller's three groups, hidden first when it
/// disconnected.
function _xrEvent(c, type, data) {
    const groups = [c.ray, c.grip, c.hand];
    if (type === 'disconnected') for (const g of groups) g.visible = false; // glue: marshal
    for (const g of groups) g.dispatchEvent({ type, data }); // glue: marshal
}
/// A group to a pose (a 4×4 matrix), hidden without one.
function _xrPut(g, m) {
    g.visible = !!m;
    if (m) new Matrix4().fromArray(m).decompose(g.position, g.quaternion, g.scale);
}
/// Hand joint `i` (16 numbers a pose in `s.joints`), made the first time.
function _xrJoint(hand, s, name, i) {
    const j = hand.joints[name] ??= hand.add(_xrGroup()) && hand.children[hand.children.length - 1];
    _xrPut(j, s.joints.subarray(16 * i, 16 * i + 16));
    j.jointRadius = s.radii[i];
}
function _xrPlace(c, s) {
    _xrPut(c.ray, s.ray);
    _xrPut(c.grip, s.grip);
    c.hand.visible = !!s.joints;
    if (!s.joints) return;
    _xr().jointNames().forEach((name, i) => _xrJoint(c.hand, s, name, i)); // glue: marshal
}
function _xrButton(renderer, mode, label, init) {
    const btn = (typeof document !== 'undefined') ? document.createElement('button') : { textContent: '', style: {} };
    btn.textContent = `${label} NOT SUPPORTED`;
    btn.disabled = true;
    (_optional.WebXr?.isSessionSupported(mode) ?? Promise.resolve(false)).then((ok) => {
        if (!ok) return;
        btn.disabled = false;
        btn.textContent = `ENTER ${label}`;
        btn.onclick = () => renderer.xr.isPresenting ? renderer.xr.getSession()?.end() : renderer.xr.start(mode, init).catch((e) => console.error(e));
        // The other button waits while this one's session runs.
        renderer.xr.addEventListener('sessionstart', () => {
            if (renderer.xr._x?.mode === mode) btn.textContent = `EXIT ${label}`;
            else btn.disabled = true;
        });
        renderer.xr.addEventListener('sessionend', () => { btn.textContent = `ENTER ${label}`; btn.disabled = false; });
    });
    return btn;
}
export class VRButton { static createButton(renderer, init) { return _xrButton(renderer, 'immersive-vr', 'VR', init); } }
export class ARButton { static createButton(renderer, init) { return _xrButton(renderer, 'immersive-ar', 'AR', init); } }
export class XRControllerModelFactory { constructor() {} createControllerModel(_controller) { return new Group(); } }
export class XRHandModelFactory { constructor() {} createHandModel(_hand) { return new Group(); } }

// ---- Candles (threers extension) ----
/// threers extension (not in three.js): a candle — wax, wick, flame and the
/// light it gives — built in Rust (`threers::extras::candle`) and flickered
/// on the renderer's clock, nothing to call per frame. `realistic` draws a
/// volumetric flame (ray-marched, `steps` per pixel) and a shadowing light;
/// otherwise a cheap glowing teardrop. Sizes are metres. `castShadow`
/// (default: when realistic) is off where shadow casters are costly — fur,
/// hair: a point light draws each into six shadow views.
///
///     const candle = new THREE.Candle({ realistic: true });
///     candle.position.set(0, 0.75, 0);   // standing on a table top
///     scene.add(candle);
export class Candle extends Object3D {
    constructor({ realistic = false, height = 0.12, radius = 0.024, wax = 0xf1e6cf, flameHeight = 0.045,
                  intensity = 0.06, steps = 64, seed = shimCandleSeed(_jsRandom()), castShadow = realistic } = {}) {
        super();
        this.type = 'Candle';
        this.isCandle = true;
        this._opts = { realistic: !!realistic, height, radius, wax: _clearColorHex(wax) ?? 0xf1e6cf, flameHeight, intensity, steps, seed, castShadow: !!castShadow };
        this._parts = [];
    }
    get realistic() { return this._opts.realistic; }
    _mirrorKind() { return 'candle'; }
    _mirrorCreate(w) {
        const o = this._opts;
        const h = w.createCandle(o.realistic, o.height, o.radius, o.wax, o.flameHeight, o.intensity, o.steps, o.seed, o.castShadow);
        this._parts = Array.from(w.candleParts(h));
        return h;
    }
    _mirrorOwnChildren() { return this._parts; }
}

// ---- CSS3DRenderer companion ----
export class CSS3DObject extends Object3D { constructor(element) { super(); this.element = element; this._isCSS3DObject = true; } }
export class CSS3DSprite extends CSS3DObject { constructor(el) { super(el); this._isCSS3DSprite = true; } }
export class CSS3DRenderer extends CSS2DRenderer {}

// MeshoptDecoder — three.js's API over threers' own Rust decoder
// (`shimMeshoptDecode`, src/wasm/shim_meshopt.rs, the one the glTF loader
// uses). meshoptimizer's wasm module only for a build without it, loaded on
// the first `await MeshoptDecoder.ready` then (it was a fetch and a wasm
// instance on each page that loads the shim, for the few that decode meshopt).
let _meshoptImpl = null;
let _meshoptReady = null;
export const MeshoptDecoder = {
    get ready() {
        _meshoptReady ??= (async () => {
            if (_optional.shimMeshoptDecode) {
                MeshoptDecoder.supported = true;
                return MeshoptDecoder;
            }
            try {
                const mod = await import('./deps/meshopt_decoder.module.js');
                // meshoptimizer's module exports it by name (no default)
                const impl = mod.MeshoptDecoder ?? mod.default;
                await impl.ready;
                _meshoptImpl = impl;
                MeshoptDecoder.supported = true;
            } catch (_) {
                MeshoptDecoder.supported = false;
            }
            return MeshoptDecoder;
        })();
        return _meshoptReady;
    },
    supported: true,
    // three.js's MeshoptDecoder calls (with the Rust decoder, usable before
    // `ready` settles)
    decodeGltfBuffer(target, count, stride, source, mode, filter) {
        _meshoptDecode(target, count, stride, source, mode, filter);
    },
    decodeVertexBuffer(target, count, stride, source, filter) {
        _meshoptDecode(target, count, stride, source, 'ATTRIBUTES', filter);
    },
    decodeIndexBuffer(target, count, stride, source) {
        _meshoptDecode(target, count, stride, source, 'TRIANGLES');
    },
    decodeIndexSequence(target, count, stride, source) {
        _meshoptDecode(target, count, stride, source, 'INDICES');
    },
    decodeGltfBufferAsync(count, stride, source, mode, filter) {
        return MeshoptDecoder.ready.then(() => {
            const target = new Uint8Array(count * stride);
            _meshoptDecode(target, count, stride, source, mode, filter);
            return target;
        });
    },
};
/// `count` × `stride` bytes into `target`: in Rust when the build has it.
function _meshoptDecode(target, count, stride, source, mode, filter) {
    if (_optional.shimMeshoptDecode) {
        target.set(_optional.shimMeshoptDecode(count, stride, source, mode, filter ?? 'NONE'));
        return;
    }
    if (!_meshoptImpl) throw new Error(MeshoptDecoder.supported === false ? 'MeshoptDecoder: the decoder module did not load' : 'MeshoptDecoder not ready — await MeshoptDecoder.ready');
    _meshoptImpl.decodeGltfBuffer(target, count, stride, source, mode, filter);
}

// ---- THREE namespace ----
/**
 * threers addition: a `ShaderMaterial` drawn behind the whole scene, over the
 * whole view — a sky, a procedural backdrop, a ray-marched scene the rest is
 * composed over. Takes a material made with `background: true`, or the
 * options for one. In the WGSL, `threers_view_ray(in.world_pos)` is the
 * camera's ray through the pixel and `in.uv` its place on screen.
 */
export class ShaderBackground extends Mesh {
    constructor(materialOrOptions = {}) {
        const material = materialOrOptions.isShaderMaterial
            ? materialOrOptions
            : new ShaderMaterial({ ...materialOrOptions, background: true });
        const geometry = new BufferGeometry();
        // Three vertices to draw; the fullscreen stage does not read them.
        geometry.setAttribute('position', new Float32BufferAttribute(new Float32Array(9), 3));
        const resolution = materialOrOptions.resolution ?? 1;
        const scaled = shimBackgroundScaled(resolution);
        // Below full resolution the material draws into a smaller half-float
        // target first, and what this mesh draws is that target, scaled up.
        const lowTarget = scaled ? new WebGLRenderTarget(1, 1, { type: HalfFloatType }) : null;
        super(geometry, scaled
            ? new ShaderMaterial({ fragment: _SHADER_BACKGROUND_UPSCALE, background: true, textures: [lowTarget.texture] })
            : material);
        this.frustumCulled = false;
        this.isShaderBackground = true;
        /** The material the background is drawn with (the upscale pass's source when `resolution` < 1). */
        this.backgroundMaterial = material;
        this.resolution = resolution;
        this._lowTarget = lowTarget;
        this._lowScene = scaled ? new Scene() : null;
        if (scaled) this._lowScene.add(new Mesh(geometry, material));
        this._lowSize = new Vector2();
    }

    onBeforeRender(renderer, scene, camera) {
        if (!this._lowScene) return;
        renderer.getDrawingBufferSize(this._lowSize);
        const [w, h] = shimBackgroundTargetSize(this._lowSize.x, this._lowSize.y, this.resolution);
        if (w !== this._lowTarget.width || h !== this._lowTarget.height) this._lowTarget.setSize(w, h);
        const previous = renderer.getRenderTarget();
        renderer.setRenderTarget(this._lowTarget);
        renderer.render(this._lowScene, camera);
        renderer.setRenderTarget(previous);
    }
}

// ShaderBackground's upscale: the low-resolution target over the whole view.
// The source already ran the tone curve (into a linear half-float target), so
// this only encodes for the frame. Clamped half a texel in: `u_samp` repeats,
// and the opposite edge would bleed into this one.
const _SHADER_BACKGROUND_UPSCALE = `
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(u_tex0, 0));
    let uv = clamp(vec2<f32>(in.uv.x, 1.0 - in.uv.y), 0.5 / size, 1.0 - 0.5 / size);
    let c = textureSampleLevel(u_tex0, u_samp, uv, 0.0).rgb;
    return vec4<f32>(framebuffer_encode(c), 1.0);
}`;

const THREE = {
    // Core
    Scene, Group, Object3D, BufferGeometry, BufferAttribute, LineSegments, Line, LineLoop, Points,
    Sprite, InstancedMesh, SkinnedMesh, Skeleton, Bone,
    PerspectiveCamera, OrthographicCamera,
    Mesh, Color, Vector2, Vector3, Vector4, Euler, Quaternion,
    Matrix3, Matrix4,
    Box2, Box3, Sphere, Ray, Plane, Triangle, Frustum,
    Spherical, Cylindrical, Line3,
    // Geometries
    BoxGeometry, SphereGeometry, PlaneGeometry, CylinderGeometry, TorusGeometry,
    CircleGeometry, RingGeometry, ConeGeometry, TorusKnotGeometry, CapsuleGeometry,
    TetrahedronGeometry, OctahedronGeometry, IcosahedronGeometry, DodecahedronGeometry,
    BoxLineGeometry, LatheGeometry, TubeGeometry, ExtrudeGeometry, EdgesGeometry,
    WireframeGeometry, ShapeGeometry, ConvexGeometry, DecalGeometry, TextGeometry,
    ParametricGeometry,
    QuadGeometry, // threers extension
    CaptionTrack, CaptionOverlay, // threers extension (`captions` feature)
    GeometryNodesGeometry, GeometryNodesSimulation, // threers extension
    MeshBuilder, meshReport, // threers extension
    imageVisibility, // threers extension
    // Materials
    MeshBasicMaterial, MeshLambertMaterial, MeshStandardMaterial,
    MeshPhongMaterial, MeshPhysicalMaterial, MeshNormalMaterial, MeshDepthMaterial,
    MeshToonMaterial, LineBasicMaterial, PointsMaterial, SpriteMaterial,
    AtmosphereMaterial,
    // Lights
    AmbientLight, DirectionalLight, PointLight, SpotLight, HemisphereLight, RectAreaLight,
    // Textures
    Texture, CubeTexture, DataTexture, CanvasTexture,
    // Curves
    LineCurve, LineCurve3, EllipseCurve, CatmullRomCurve3, Path, Shape,
    QuadraticBezierCurve, CubicBezierCurve, QuadraticBezierCurve3, CubicBezierCurve3,
    SplineCurve, ArcCurve,
    // Animation
    AnimationClip, AnimationMixer, KeyframeTrack,
    BooleanKeyframeTrack, NumberKeyframeTrack, ColorKeyframeTrack, QuaternionKeyframeTrack,
    VectorKeyframeTrack, StringKeyframeTrack,
    AnimationObjectGroup, AnimationUtils,
    // Controls
    OrbitControls, TrackballControls, FirstPersonControls, PointerLockControls,
    DragControls, ArcballControls, MapControls, FlyControls, TransformControls,
    TransformControlsGizmo, TransformControlsPlane, TOUCH,
    CameraAnimator, CameraPath, ShotTimeline, speedRamp,
    Tween, Spring, Timeline, ObjectSpring, PoseBlend, TrackModifier,
    PropertyBinding, PropertyMixer, AnimationAction,
    // Loaders
    OBJLoader, STLLoader, PLYLoader, RGBELoader, FileLoader, ImageLoader, TextureLoader,
    FontLoader, Font, MaterialLoader, BufferGeometryLoader, ObjectLoader, AnimationLoader,
    AudioLoader, CubeTextureLoader, GLTFLoader, FBXLoader, ColladaLoader, EXRLoader,
    KTX2Loader, DRACOLoader, LoadingManager, DefaultLoadingManager,
    // Audio
    AudioListener, Audio,
    // Post-fx
    EffectComposer, RenderPass, UnrealBloomPass, FXAAShader, FXAAPass,
    OutlinePass, SSAOPass, SSRPass, GlitchPass, FilmPass, DotScreenPass, HalftonePass,
    seedRandom, unseedRandom,
    ShaderPass, TexturePass, CubeTexturePass, MaskPass, ClearMaskPass, ClearPass, CopyShader,
    FilmShader, DotScreenShader, HalftoneShader, DigitalGlitch, LuminosityShader,
    LuminosityHighPassShader, OutputShader, InvertShader,
    BrightnessContrastShader, HueSaturationShader, ExposureShader, GammaCorrectionShader,
    VignetteShader, RGBShiftShader, SepiaShader, ColorifyShader, BleachBypassShader,
    TechnicolorShader, ColorCorrectionShader, SobelOperatorShader, HorizontalBlurShader,
    VerticalBlurShader, KaleidoShader, MirrorShader,
    LensDistortionShader, KuwaharaShader, CRTShader, HeatHazeShader,
    CASShader, DitherShader, PosterizeShader, HatchingShader, LensDropsShader,
    ScopeShader, PrintShader, VisionShader, VHSShader, ZoomBlurShader, LetterboxShader,
    LightLeakShader, LensFrostShader, ColorVisionShader,
    PaniniShader, PaletteShader, MosaicShader, SelectiveColorShader, ChromaKeyShader,
    AsciiShader, LensVignetteShader,
    // Helpers
    AxesHelper, GridHelper, BoxHelper, PolarGridHelper,
    DirectionalLightHelper, HemisphereLightHelper, PointLightHelper, SpotLightHelper,
    CameraHelper, ArrowHelper, PlaneHelper, SkeletonHelper,
    QuadView, // threers extension
    Fur, // threers extension
    SDF, // threers extension
    SoftBody, // threers extension
    TimeSmear, // threers extension
    Hair, // threers extension
    Particles, // threers extension
    SnowCover, // threers extension
    SandBed, // threers extension
    Weather, // threers extension
    DesertSky, // threers extension
    Spindrift, // threers extension
    desertTime, // threers extension
    // Extras
    SimplexNoise, Octree, MarchingCubes,
    CSS2DRenderer, SVGRenderer,
    Stats, Raycaster, Clock,
    EventDispatcher,
    WebGLRenderTarget, WebGLCubeRenderTarget, WebGL3DRenderTarget,
    WebGLRenderer, WebGPURenderer,
    // Bases + variants added for full coverage
    Camera, Material, Light, LightShadow, LightProbe, Curve, CurvePath, Loader,
    Interpolant, LinearInterpolant, CubicInterpolant, DiscreteInterpolant, QuaternionLinearInterpolant,
    ArrayCamera, StereoCamera, CubeCamera,
    LineDashedMaterial, MeshMatcapMaterial, MeshDistanceMaterial,
    ShadowMaterial, ShaderMaterial, RawShaderMaterial, ShaderBackground,
    DepthTexture, VideoTexture, CompressedTexture, CompressedArrayTexture, CompressedCubeTexture,
    Data3DTexture, DataArrayTexture, FramebufferTexture, Source,
    Int8BufferAttribute, Int16BufferAttribute, Int32BufferAttribute,
    Uint8BufferAttribute, Uint8ClampedBufferAttribute, Uint16BufferAttribute, Uint32BufferAttribute,
    Float16BufferAttribute, Float32BufferAttribute, Float64BufferAttribute,
    InstancedBufferAttribute, InterleavedBuffer, InterleavedBufferAttribute,
    InstancedInterleavedBuffer, GLBufferAttribute, InstancedBufferGeometry,
    AmbientLightProbe, HemisphereLightProbe,
    DirectionalLightShadow, PointLightShadow, SpotLightShadow,
    BatchedMesh, LOD,
    Box3Helper, VertexNormalsHelper, RectAreaLightHelper,
    RectAreaLightUniformsLib, RectAreaLightTexturesLib,
    LoaderUtils, DataTextureLoader, CompressedTextureLoader, ImageBitmapLoader,
    Cache, Fog, FogExp2, Layers, SphericalHarmonics3,
    Uniform, UniformsGroup, UniformsLib, UniformsUtils, ShaderChunk, ShaderLib,
    ImageUtils, DataUtils, ShapeUtils,
    AudioContext, AudioAnalyser, PositionalAudio,
    PMREMGenerator,
    // Utilities
    MathUtils, REVISION, ColorManagement,
    // ---- constants (three.js compatibility shims) ----
    // Pixel formats
    RGBAFormat: 1023, RGBFormat: 1022, RGFormat: 1030, RedFormat: 1028,
    LuminanceFormat: 1024, LuminanceAlphaFormat: 1025, AlphaFormat: 1021,
    DepthFormat: 1026, DepthStencilFormat: 1027,
    RedIntegerFormat: 1029, RGIntegerFormat: 1031, RGBIntegerFormat: 1032, RGBAIntegerFormat: 1033,
    // Texel types
    UnsignedByteType: 1009, ByteType: 1010, ShortType: 1011, UnsignedShortType: 1012,
    IntType: 1013, UnsignedIntType: 1014, FloatType: 1015, HalfFloatType: 1016,
    UnsignedShort4444Type: 1017, UnsignedShort5551Type: 1018,
    UnsignedInt248Type: 1019, UnsignedInt5999Type: 35902,
    // Filters
    NearestFilter: 1003, LinearFilter: 1006,
    NearestMipmapNearestFilter: 1004, LinearMipmapNearestFilter: 1007,
    NearestMipmapLinearFilter: 1005, LinearMipmapLinearFilter: 1008,
    // Wrapping
    RepeatWrapping: 1000, ClampToEdgeWrapping: 1001, MirroredRepeatWrapping: 1002,
    // Sides
    FrontSide: 0, BackSide: 1, DoubleSide: 2,
    // Blending
    NoBlending: 0, NormalBlending: 1, AdditiveBlending: 2, SubtractiveBlending: 3,
    MultiplyBlending: 4, CustomBlending: 5,
    // Blend equations
    AddEquation: 100, SubtractEquation: 101, ReverseSubtractEquation: 102,
    MinEquation: 103, MaxEquation: 104,
    // Blend factors
    ZeroFactor: 200, OneFactor: 201, SrcColorFactor: 202, OneMinusSrcColorFactor: 203,
    SrcAlphaFactor: 204, OneMinusSrcAlphaFactor: 205, DstAlphaFactor: 206, OneMinusDstAlphaFactor: 207,
    DstColorFactor: 208, OneMinusDstColorFactor: 209, SrcAlphaSaturateFactor: 210,
    // Depth funcs
    NeverDepth: 0, AlwaysDepth: 1, LessDepth: 2, LessEqualDepth: 3,
    EqualDepth: 4, GreaterEqualDepth: 5, GreaterDepth: 6, NotEqualDepth: 7,
    // Stencil ops
    KeepStencilOp: 7680, ZeroStencilOp: 0, ReplaceStencilOp: 7681, IncrementStencilOp: 7682,
    DecrementStencilOp: 7283, IncrementWrapStencilOp: 34055, DecrementWrapStencilOp: 34056, InvertStencilOp: 5386,
    // Stencil funcs
    NeverStencilFunc: 512, AlwaysStencilFunc: 519, LessStencilFunc: 513, LessEqualStencilFunc: 515,
    EqualStencilFunc: 514, GreaterEqualStencilFunc: 518, GreaterStencilFunc: 516, NotEqualStencilFunc: 517,
    // Color spaces
    SRGBColorSpace: 'srgb', LinearSRGBColorSpace: 'srgb-linear',
    DisplayP3ColorSpace: 'display-p3', LinearDisplayP3ColorSpace: 'display-p3-linear',
    NoColorSpace: '',
    // Tone mapping
    NoToneMapping: 0, LinearToneMapping: 1, ReinhardToneMapping: 2,
    CineonToneMapping: 3, ACESFilmicToneMapping: 4, AgXToneMapping: 6, NeutralToneMapping: 7,
    // Mappings (env map / refraction)
    UVMapping: 300, CubeReflectionMapping: 301, CubeRefractionMapping: 302,
    EquirectangularReflectionMapping: 303, EquirectangularRefractionMapping: 304,
    CubeUVReflectionMapping: 306,
    // Depth packing
    BasicDepthPacking: 3200, RGBADepthPacking: 3201,
    // Texture encoding (pre-r155 names, kept for backwards compat)
    LinearEncoding: 3000, sRGBEncoding: 3001,
    // Constants for objects
    DefaultUp: { x: 0, y: 1, z: 0 },
    // Loop modes
    LoopOnce: 2200, LoopRepeat: 2201, LoopPingPong: 2202,
    // Interpolation modes
    InterpolateDiscrete: 2300, InterpolateLinear: 2301, InterpolateSmooth: 2302,
    // Ending modes
    ZeroCurvatureEnding: 2400, ZeroSlopeEnding: 2401, WrapAroundEnding: 2402,
    // Triangle drawing
    TrianglesDrawMode: 0, TriangleStripDrawMode: 1, TriangleFanDrawMode: 2,
    // (the old Layers object stub is superseded by the proper Layers class below)
    // Animation blend modes
    NormalAnimationBlendMode: 2500, AdditiveAnimationBlendMode: 2501,
    AttachedBindMode: 'attached', DetachedBindMode: 'detached',
    // Shadow map types
    BasicShadowMap: 0, PCFShadowMap: 1, PCFSoftShadowMap: 2, VSMShadowMap: 3,
    // Cull face modes
    CullFaceNone: 0, CullFaceBack: 1, CullFaceFront: 2, CullFaceFrontBack: 3,
    // Compare modes (depth/sampler)
    NeverCompare: 512, LessCompare: 513, EqualCompare: 514, LessEqualCompare: 515,
    GreaterCompare: 516, NotEqualCompare: 517, GreaterEqualCompare: 518, AlwaysCompare: 519,
    // Buffer usage hints
    StaticDrawUsage: 35044, DynamicDrawUsage: 35048, StreamDrawUsage: 35040,
    StaticReadUsage: 35045, DynamicReadUsage: 35049, StreamReadUsage: 35041,
    StaticCopyUsage: 35046, DynamicCopyUsage: 35050, StreamCopyUsage: 35042,
    // GLSL versions
    GLSL1: '100', GLSL3: '300 es',
    // Normal map types
    TangentSpaceNormalMap: 0, ObjectSpaceNormalMap: 1,
    // Transfer (color)
    LinearTransfer: 'linear', SRGBTransfer: 'srgb',
    // Compressed format codes — three.js exposes constants, our impl ignores them
    RGB_S3TC_DXT1_Format: 33776, RGBA_S3TC_DXT1_Format: 33777,
    RGBA_S3TC_DXT3_Format: 33778, RGBA_S3TC_DXT5_Format: 33779,
    RGB_PVRTC_4BPPV1_Format: 35840, RGB_PVRTC_2BPPV1_Format: 35841,
    RGBA_PVRTC_4BPPV1_Format: 35842, RGBA_PVRTC_2BPPV1_Format: 35843,
    RGB_ETC1_Format: 36196, RGB_ETC2_Format: 37492, RGBA_ETC2_EAC_Format: 37496,
    RGBA_ASTC_4x4_Format: 37808, RGBA_ASTC_5x4_Format: 37809, RGBA_ASTC_5x5_Format: 37810,
    RGBA_ASTC_6x5_Format: 37811, RGBA_ASTC_6x6_Format: 37812, RGBA_ASTC_8x5_Format: 37813,
    RGBA_ASTC_8x6_Format: 37814, RGBA_ASTC_8x8_Format: 37815, RGBA_ASTC_10x5_Format: 37816,
    RGBA_ASTC_10x6_Format: 37817, RGBA_ASTC_10x8_Format: 37818, RGBA_ASTC_10x10_Format: 37819,
    RGBA_ASTC_12x10_Format: 37820, RGBA_ASTC_12x12_Format: 37821,
    RGB_BPTC_SIGNED_Format: 36494, RGB_BPTC_UNSIGNED_Format: 36495,
    RGBA_BPTC_Format: 36492, RED_RGTC1_Format: 36283, SIGNED_RED_RGTC1_Format: 36284,
    RED_GREEN_RGTC2_Format: 36285, SIGNED_RED_GREEN_RGTC2_Format: 36286,
    // ---- examples/jsm add-ons (not in canonical core, but commonly imported) ----
    OBB, Capsule, ImprovedNoise, ConvexHull,
    RoundedBoxGeometry, TeapotGeometry, ParametricGeometries,
    LineMaterial, LineGeometry, LineSegmentsGeometry, Line2, LineSegments2, Wireframe,
    BufferGeometryUtils, geometryToBufferGeometry, SceneUtils, SkeletonUtils, RoomEnvironment,
    MTLLoader, OBJExporter, STLExporter, PLYExporter, GLTFExporter, EXRExporter,
    NO_COMPRESSION, ZIPS_COMPRESSION, ZIP_COMPRESSION, MeshoptDecoder,
    Reflector, Refractor, Water, Sky, Lensflare,
    VRButton, ARButton, XRControllerModelFactory, XRHandModelFactory, Candle,
    CSS3DObject, CSS3DSprite, CSS3DRenderer,
    BokehPass, SAOPass, SMAAPass, TAARenderPass, SSAARenderPass, AfterimagePass, BloomPass,
    OutputPass, TransitionPass, RenderTransitionPass, LUTPass, RenderPixelatedPass,
    AdaptiveToneMappingPass, InvertPass, SharpenPass, GrainPass, MotionBlurPass, GodRaysPass, LensFlarePass, DepthOfFieldPass, InkEdgesPass, GTAOPass,
    HalationPass, HeightFogPass, ContactShadowsPass, SSGIPass, SubsurfacePass, TemporalAAPass,
    OilPaintPass, PixelSortPass, AutoExposurePass, LocalToneMapPass,
    TemporalUpscalePass, StarburstPass, GlarePass, AccumulatePass, ScopesPass, WatercolorPass, CelShadingPass, FormStudyPass,
    RollingShutterPass, UnderwaterPass,
    DatamoshPass, FrameInterpolationPass, PrecipitationPass, StereoPass, PencilSketchPass,
    // Missing tail — final constants and aliases for full canonical coverage.
    ConstantAlphaFactor: 211, OneMinusConstantAlphaFactor: 212,
    ConstantColorFactor: 213, OneMinusConstantColorFactor: 214,
    CustomToneMapping: 5,
    // Pre-r155 filter aliases (deprecated capitalization)
    LinearMipMapLinearFilter: 1008, LinearMipMapNearestFilter: 1007,
    NearestMipMapLinearFilter: 1005, NearestMipMapNearestFilter: 1004,
    // Reflectivity combine modes for MeshBasicMaterial
    MultiplyOperation: 0, MixOperation: 1, AddOperation: 2,
    // Aliases (`RenderTarget`/`WebGLArrayRenderTarget` collapse onto our impl).
    RenderTarget: WebGLRenderTarget, WebGLArrayRenderTarget: WebGLRenderTarget,
    // ShapePath: subpaths sorted into shapes and holes (in Rust).
    ShapePath,
    // PolyhedronGeometry: subdivision-based polyhedron — alias to icosahedron for now.
    PolyhedronGeometry: class PolyhedronGeometry { constructor(_vertices, _indices, radius = 1, detail = 0) { Object.assign(this, new IcosahedronGeometry(radius, detail)); this.type = 'PolyhedronGeometry'; } },
    // Video / animation export (native-codec wasm)
    VideoFormat,
    BrowserVideoFormat,
    VideoExporter,
    VideoExportResult,
    VideoExportError,
    VideoExportErrorCode,
    VideoExportEvent,
    VideoExportProgressEvent,
    VideoEncodeWorker,
    emitProgress,
    isVideoExportAvailable,
    assertVideoExportAvailable,
    parseVideoFormat,
    formatVideoProgress,
    formatBytes,
    alignVideoSize,
    encodeVideoFrames,
    encodeVideoFramesInWorker,
    downloadVideoBytes,
    encodeAndDownloadVideoFrames,
    captureSceneFrames,
    exportSceneVideo,
    exportAndDownloadSceneVideo,
    encodeGifRgba,
    encodeApngRgba,
    encodeWebmRgba,
    videoMimeType,
    videoFilename,
};

if (typeof window !== 'undefined') {
    window.THREE = THREE;
}

/// three.js `Material.clone()` for the wasm-backed materials, which do not
/// extend `Material`: a new material of the same class made from this one's
/// options, then every other property it holds set on the copy (through the
/// setters, so the wasm side follows). Colours and vectors are copied,
/// textures shared, as three.js does.
function _cloneShimMaterial(src) {
    const opts = {};
    for (const k of Object.keys(src)) {
        if (k.startsWith('_') || k.startsWith('is') || k === 'uuid' || k === 'id' || k === 'version' || k === 'type') continue;
        const v = src[k];
        if (typeof v === 'function') continue;
        opts[k] = (v?.isColor || v?.isVector2) ? v.clone() : v;
    }
    const out = new src.constructor(opts);
    for (const [k, v] of Object.entries(opts)) {
        if (v === undefined) continue;
        const cur = out[k];
        try {
            if ((cur?.isColor && v?.isColor) || (cur?.isVector2 && v?.isVector2)) cur.copy(v);
            else if (k === 'userData' && v && typeof v === 'object') out[k] = JSON.parse(JSON.stringify(v));
            else if (cur !== v) out[k] = v;
        } catch { /* a read-only property */ }
    }
    return out;
}
for (const C of [MeshBasicMaterial, MeshLambertMaterial, MeshStandardMaterial, MeshPhongMaterial, MeshPhysicalMaterial,
    MeshNormalMaterial, MeshDepthMaterial, MeshToonMaterial, LineBasicMaterial, PointsMaterial, SpriteMaterial,
    MeshMatcapMaterial, MeshDistanceMaterial, ShadowMaterial]) {
    if (typeof C.prototype.clone !== 'function') {
        Object.defineProperty(C.prototype, 'clone', { value() { return _cloneShimMaterial(this); }, writable: true, configurable: true });
    }
}

export default THREE;
