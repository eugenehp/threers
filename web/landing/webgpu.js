// Tell a visitor up front what their browser can run: WebGPU for every demo,
// WebGL2 for the ones that fall back to it, neither for the whiteboard alone.
// Fills `.gpu-note` and returns what it found ('webgpu' | 'webgl2' | 'none').

export async function detectGpu() {
    if (navigator.gpu) {
        try {
            if (await navigator.gpu.requestAdapter()) return 'webgpu';
        } catch { /* no adapter */ }
    }
    try {
        if (document.createElement('canvas').getContext('webgl2')) return 'webgl2';
    } catch { /* no context */ }
    return 'none';
}

export async function showGpuNote(el = document.querySelector('.gpu-note')) {
    const gpu = await detectGpu();
    if (!el) return gpu;
    const secure = window.isSecureContext;
    el.dataset.state = gpu;
    if (gpu === 'webgpu') {
        el.innerHTML = '<strong>Your browser runs WebGPU</strong>: every demo works here.';
    } else if (gpu === 'webgl2') {
        el.innerHTML = '<strong>No WebGPU in this browser</strong>' +
            (secure ? '' : ' (it needs https)') +
            ': demos marked <span class="badge">WebGL2</span> still run. ' +
            'For the rest use a recent Chrome or Edge, or Safari 26 and later.';
    } else {
        el.innerHTML = '<strong>Neither WebGPU nor WebGL2 is available here</strong>: ' +
            'only the whiteboard runs. Try a recent Chrome, Edge, Safari or Firefox.';
    }
    return gpu;
}
