/**
 * Whether the browser runs the editor: WebAssembly with its 128-bit SIMD instructions, which the
 * editor's module uses, and WebGPU or WebGL 2, with which the editor draws.
 */

/** The smallest module that uses SIMD: one function that returns `i8x16.popcnt` of a splat. It
 * validates only where WebAssembly has the SIMD instructions. */
const SIMD_PROBE = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15,
  253, 98, 11,
]);

/** Whether WebAssembly has the SIMD instructions here. */
export function hasWasmSimd(): boolean {
  if (typeof WebAssembly !== "object" || typeof WebAssembly.validate !== "function") {
    return false;
  }
  try {
    return WebAssembly.validate(SIMD_PROBE);
  } catch {
    return false;
  }
}

/** Whether the page can draw with WebGPU or WebGL 2. */
function hasGraphics(): boolean {
  if (typeof navigator !== "undefined" && Reflect.get(navigator, "gpu") != null) {
    return true;
  }
  if (typeof document === "undefined") {
    return false;
  }
  try {
    return document.createElement("canvas").getContext("webgl2") !== null;
  } catch {
    return false;
  }
}

/**
 * Whether this browser runs the editor: WebAssembly with SIMD, and WebGPU or WebGL 2. A page
 * shows its viewer, such as `@f-office/docs`, where it does not.
 */
export function canRunDocsEditor(): boolean {
  return hasWasmSimd() && hasGraphics();
}
