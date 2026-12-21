import { GenieInput, genieIndices, genieUVs, genieVertices } from './geometry';

export interface GenieRendererCallbacks {
  onAvailabilityChange?: (available: boolean) => void;
  onContextRestored?: () => void;
}

const CONTEXT_OPTIONS: WebGLContextAttributes = {
  alpha: true,
  premultipliedAlpha: true,
  antialias: false,
  depth: false,
  stencil: false,
  preserveDrawingBuffer: false,
  failIfMajorPerformanceCaveat: true,
  powerPreference: 'low-power',
};

const VERTEX_SHADER_SRC = `#version 300 es
in vec2 aPos;
in vec2 aUv;
uniform vec2 uViewport;
uniform float uDpr;
out vec2 vUv;
void main() {
  vec2 px = aPos * uDpr;
  vec2 clip = (px / uViewport) * 2.0 - 1.0;
  gl_Position = vec4(clip.x, -clip.y, 0.0, 1.0);
  vUv = aUv;
}`;

const FRAGMENT_SHADER_SRC = `#version 300 es
precision mediump float;
in vec2 vUv;
uniform sampler2D uTex;
out vec4 outColor;
void main() {
  outColor = texture(uTex, vUv);
}`;

let cachedAvailability: boolean | null = null;

/**
 * Checks whether hardware-accelerated WebGL2 is available.
 * Re-probes until a definitive result is obtained on the current page session.
 */
export function isGenieWebGLAvailable(): boolean {
  if (typeof document === 'undefined') return false;
  if (cachedAvailability === true) return true;
  try {
    const probe = document.createElement('canvas');
    probe.width = 1;
    probe.height = 1;
    const gl = probe.getContext('webgl2', CONTEXT_OPTIONS) as WebGL2RenderingContext | null;
    if (!gl) {
      cachedAvailability = false;
      return false;
    }
    gl.getExtension('WEBGL_lose_context')?.loseContext();
    cachedAvailability = true;
    return true;
  } catch {
    cachedAvailability = false;
    return false;
  }
}

export class GenieRenderer {
  private readonly canvas: HTMLCanvasElement;
  private readonly cols: number;
  private readonly rows: number;
  private readonly callbacks: GenieRendererCallbacks;
  private readonly verts: Float32Array;
  private readonly uvs: Float32Array;
  private readonly indices: Uint16Array;
  private readonly pixelSample = new Uint8Array(4);

  private gl: WebGL2RenderingContext | null = null;
  private program: WebGLProgram | null = null;
  private vao: WebGLVertexArrayObject | null = null;
  private posBuf: WebGLBuffer | null = null;
  private uvBuf: WebGLBuffer | null = null;
  private idxBuf: WebGLBuffer | null = null;
  private texture: WebGLTexture | null = null;
  private uViewport: WebGLUniformLocation | null = null;
  private uDpr: WebGLUniformLocation | null = null;
  private uTex: WebGLUniformLocation | null = null;

  private dpr = 1;
  private hasTexture = false;
  private available = false;
  private disposed = false;
  public lastDrawNonEmpty = false;

  constructor(
    canvas: HTMLCanvasElement,
    cols: number,
    rows: number,
    callbacks: GenieRendererCallbacks = {}
  ) {
    this.canvas = canvas;
    this.cols = cols;
    this.rows = rows;
    this.callbacks = callbacks;

    this.verts = new Float32Array((cols + 1) * (rows + 1) * 2);
    this.uvs = genieUVs(cols, rows);
    this.indices = genieIndices(cols, rows);

    this.canvas.addEventListener('webglcontextlost', this.handleContextLost, false);
    this.canvas.addEventListener('webglcontextrestored', this.handleContextRestored, false);

    this.initContext();
  }

  public isAvailable(): boolean {
    return this.available && !this.disposed && Boolean(this.gl) && !this.gl?.isContextLost();
  }

  public hasUploadedTexture(): boolean {
    return this.hasTexture;
  }

  private compileShader(gl: WebGL2RenderingContext, type: number, source: string): WebGLShader {
    const shader = gl.createShader(type);
    if (!shader) throw new Error('Failed to create shader');
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
      const log = gl.getShaderInfoLog(shader) || 'Unknown shader compile error';
      gl.deleteShader(shader);
      throw new Error(log);
    }
    return shader;
  }

  private initContext(): void {
    try {
      const gl = this.canvas.getContext('webgl2', CONTEXT_OPTIONS) as WebGL2RenderingContext | null;
      if (!gl || gl.isContextLost()) {
        this.setAvailable(false);
        return;
      }

      const vs = this.compileShader(gl, gl.VERTEX_SHADER, VERTEX_SHADER_SRC);
      const fs = this.compileShader(gl, gl.FRAGMENT_SHADER, FRAGMENT_SHADER_SRC);
      const program = gl.createProgram();
      if (!program) throw new Error('Failed to create WebGL program');

      gl.attachShader(program, vs);
      gl.attachShader(program, fs);
      gl.bindAttribLocation(program, 0, 'aPos');
      gl.bindAttribLocation(program, 1, 'aUv');
      gl.linkProgram(program);
      gl.deleteShader(vs);
      gl.deleteShader(fs);

      if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
        const log = gl.getProgramInfoLog(program) || 'Unknown program link error';
        gl.deleteProgram(program);
        throw new Error(log);
      }

      const vao = gl.createVertexArray();
      const posBuf = gl.createBuffer();
      const uvBuf = gl.createBuffer();
      const idxBuf = gl.createBuffer();
      const texture = gl.createTexture();
      if (!vao || !posBuf || !uvBuf || !idxBuf || !texture) {
        throw new Error('Failed to allocate WebGL resources');
      }

      gl.bindVertexArray(vao);

      gl.bindBuffer(gl.ARRAY_BUFFER, posBuf);
      gl.bufferData(gl.ARRAY_BUFFER, this.verts.byteLength, gl.DYNAMIC_DRAW);
      gl.enableVertexAttribArray(0);
      gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);

      gl.bindBuffer(gl.ARRAY_BUFFER, uvBuf);
      gl.bufferData(gl.ARRAY_BUFFER, this.uvs, gl.STATIC_DRAW);
      gl.enableVertexAttribArray(1);
      gl.vertexAttribPointer(1, 2, gl.FLOAT, false, 0, 0);

      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, idxBuf);
      gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, this.indices, gl.STATIC_DRAW);

      gl.bindVertexArray(null);

      gl.bindTexture(gl.TEXTURE_2D, texture);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);

      this.gl = gl;
      this.program = program;
      this.vao = vao;
      this.posBuf = posBuf;
      this.uvBuf = uvBuf;
      this.idxBuf = idxBuf;
      this.texture = texture;
      this.uViewport = gl.getUniformLocation(program, 'uViewport');
      this.uDpr = gl.getUniformLocation(program, 'uDpr');
      this.uTex = gl.getUniformLocation(program, 'uTex');
      this.hasTexture = false;
      this.setAvailable(true);
      cachedAvailability = true;
    } catch {
      this.releaseGlObjects();
      this.setAvailable(false);
    }
  }

  private setAvailable(next: boolean): void {
    if (this.available === next) return;
    this.available = next;
    this.callbacks.onAvailabilityChange?.(next);
  }

  private handleContextLost = (event: Event): void => {
    event.preventDefault();
    this.hasTexture = false;
    this.setAvailable(false);
  };

  private handleContextRestored = (): void => {
    if (this.disposed) return;
    this.initContext();
    if (this.available) {
      this.callbacks.onContextRestored?.();
    }
  };

  public resize(cssWidth: number, cssHeight: number, dpr: number): void {
    this.dpr = dpr > 0 ? dpr : 1;
    const width = Math.max(1, Math.round(cssWidth * this.dpr));
    const height = Math.max(1, Math.round(cssHeight * this.dpr));
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width;
      this.canvas.height = height;
    }
  }

  /**
   * Uploads an untainted HTMLImageElement snapshot to GPU memory.
   * Always called when a snapshot completes, never during frame 0 of an animation.
   */
  public uploadTexture(image: HTMLImageElement): boolean {
    const gl = this.gl;
    if (!gl || !this.texture || !this.isAvailable()) return false;
    try {
      gl.bindTexture(gl.TEXTURE_2D, this.texture);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, image);
      gl.generateMipmap(gl.TEXTURE_2D);
      this.hasTexture = true;
      return true;
    } catch {
      this.hasTexture = false;
      return false;
    }
  }

  public draw(input: Omit<GenieInput, 'cols' | 'rows'>, verifyCenterPixel = false): boolean {
    const gl = this.gl;
    if (!gl || !this.program || !this.vao || !this.posBuf || !this.texture) return false;
    if (!this.isAvailable() || !this.hasTexture) return false;

    genieVertices({ ...input, cols: this.cols, rows: this.rows }, this.verts);

    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);

    gl.useProgram(this.program);
    gl.uniform2f(this.uViewport, this.canvas.width, this.canvas.height);
    gl.uniform1f(this.uDpr, this.dpr);

    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
    gl.uniform1i(this.uTex, 0);

    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.posBuf);
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, this.verts);
    gl.drawElements(gl.TRIANGLES, this.indices.length, gl.UNSIGNED_SHORT, 0);
    gl.bindVertexArray(null);

    if (verifyCenterPixel) {
      const midIdx = (Math.floor(this.rows / 2) * (this.cols + 1) + Math.floor(this.cols / 2)) * 2;
      const sx = Math.max(0, Math.min(this.canvas.width - 1, Math.round(this.verts[midIdx] * this.dpr)));
      const sy = Math.max(
        0,
        Math.min(this.canvas.height - 1, Math.round(this.canvas.height - this.verts[midIdx + 1] * this.dpr))
      );
      gl.readPixels(sx, sy, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, this.pixelSample);
      this.lastDrawNonEmpty = this.pixelSample[3] > 0;
    }

    return true;
  }

  public clear(): void {
    const gl = this.gl;
    if (!gl || gl.isContextLost()) return;
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
  }

  private releaseGlObjects(): void {
    const gl = this.gl;
    if (gl && !gl.isContextLost()) {
      if (this.texture) gl.deleteTexture(this.texture);
      if (this.posBuf) gl.deleteBuffer(this.posBuf);
      if (this.uvBuf) gl.deleteBuffer(this.uvBuf);
      if (this.idxBuf) gl.deleteBuffer(this.idxBuf);
      if (this.vao) gl.deleteVertexArray(this.vao);
      if (this.program) gl.deleteProgram(this.program);
    }
    this.texture = null;
    this.posBuf = null;
    this.uvBuf = null;
    this.idxBuf = null;
    this.vao = null;
    this.program = null;
    this.uViewport = null;
    this.uDpr = null;
    this.uTex = null;
    this.hasTexture = false;
    this.gl = null;
  }

  public dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.canvas.removeEventListener('webglcontextlost', this.handleContextLost, false);
    this.canvas.removeEventListener('webglcontextrestored', this.handleContextRestored, false);
    this.releaseGlObjects();
  }
}
