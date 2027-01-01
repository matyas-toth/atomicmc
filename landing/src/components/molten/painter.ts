import { FRAGMENT, KINDS, VERTEX, type Kind } from "./shader";

/** What one picture looks like. Sizes are in CSS pixels. */
export type Look = {
  kind: Kind;
  seed: number;
  glow: number;
  calm: [number, number, number, number];
  speed: number;
  width: number;
  height: number;
  ratio: number;
  seen: boolean;
};

type Surface = HTMLCanvasElement | OffscreenCanvas;
type Picture = { surface: Surface; context: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D; look: Look; glow: number; dirty: boolean };

const UNIFORMS = ["size", "time", "seed", "glow", "calm", "dpr", "kind"] as const;

/**
 * Draws all pictures with one WebGL context, because browsers only allow a few, and copies each to its place. It runs in
 * a worker wherever that is possible, so that the page never waits for it.
 */
export class Painter {
  private pictures = new Map<number, Picture>();
  private gl: WebGLRenderingContext | null;
  private at = {} as Record<(typeof UNIFORMS)[number], WebGLUniformLocation | null>;
  private running = false;
  private last = 0;
  private next = 0;
  private before = 0;
  private changed = 0;
  private pace = 16;
  private quality = 1;

  constructor(
    private canvas: Surface,
    private still: boolean,
  ) {
    const gl = (this.gl = canvas.getContext("webgl", { preserveDrawingBuffer: true, antialias: false }) as WebGLRenderingContext | null);
    if (!gl) return;
    // Without a graphics card, the processor would have to draw every picture.
    const info = gl.getExtension("WEBGL_debug_renderer_info");
    if (info && /swiftshader|llvmpipe|software|basic render/i.test(String(gl.getParameter(info.UNMASKED_RENDERER_WEBGL)))) {
      this.still = true;
      this.quality = 0.5;
    }
    const program = gl.createProgram();
    for (const [kind, source] of [
      [gl.VERTEX_SHADER, VERTEX],
      [gl.FRAGMENT_SHADER, FRAGMENT],
    ] as const) {
      const shader = gl.createShader(kind)!;
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
    }
    gl.bindAttribLocation(program, 0, "p");
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      console.error(gl.getProgramInfoLog(program));
      this.gl = null;
      return;
    }
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    for (const name of UNIFORMS) this.at[name] = gl.getUniformLocation(program, name);
  }

  add(id: number, surface: Surface, look: Look) {
    const context = surface.getContext("2d") as Picture["context"] | null;
    if (!this.gl || !context) return;
    this.pictures.set(id, { surface, context, look, glow: look.glow, dirty: true });
    if (!this.running) requestAnimationFrame(this.tick);
    this.running = true;
  }

  change(id: number, look: Partial<Look>) {
    const picture = this.pictures.get(id);
    if (picture) Object.assign(picture, { look: { ...picture.look, ...look }, dirty: true });
  }

  remove(id: number) {
    this.pictures.delete(id);
  }

  private tick = (now: number) => {
    this.running = this.pictures.size > 0;
    if (this.running) requestAnimationFrame(this.tick);
    this.adapt(now);
    // Slow light does not need more than 30 pictures a second.
    if (now - this.last < 32) return;
    this.last = now;
    const begin = performance.now();
    const all = [...this.pictures.values()];
    for (let i = 0; i < all.length; i++) {
      const picture = all[this.next++ % all.length];
      const goal = picture.look.glow;
      const moves = Math.abs(goal - picture.glow) > 0.004;
      if (!picture.look.seen || !(picture.dirty || moves || !this.still)) continue;
      picture.glow = moves && !this.still ? picture.glow + (goal - picture.glow) * 0.09 : goal;
      this.paint(picture, now / 1000);
      // Whoever is left is the first of the next round.
      if (performance.now() - begin > 8) break;
    }
  };

  /** Fewer pixels when the device cannot keep up, and in the end light that stands still. */
  private adapt(now: number) {
    const gap = now - this.before;
    this.before = now;
    if (this.still || gap > 400) return;
    this.pace += (gap - this.pace) * 0.05;
    if (this.pace < 34 || now - this.changed < 1500) return;
    this.changed = now;
    this.pace = 16;
    if (this.quality > 0.5) this.quality -= 0.25;
    else this.still = true;
  }

  private paint(picture: Picture, now: number) {
    const gl = this.gl!;
    const { surface, context, look } = picture;
    const ratio = Math.min(look.ratio, 1.5) * Math.min(1, 1600 / Math.max(look.width, 1)) * this.quality;
    const [w, h] = [Math.round(look.width * ratio), Math.round(look.height * ratio)];
    if (!w || !h) return;
    if (surface.width !== w || surface.height !== h) [surface.width, surface.height] = [w, h];
    if (this.canvas.width < w) this.canvas.width = w;
    if (this.canvas.height < h) this.canvas.height = h;
    const u = this.at;
    gl.viewport(0, 0, w, h);
    gl.uniform2f(u.size, w, h);
    gl.uniform1f(u.time, this.still ? 0 : now * look.speed);
    gl.uniform1f(u.seed, look.seed);
    gl.uniform1f(u.glow, picture.glow);
    gl.uniform4f(u.calm, ...look.calm);
    gl.uniform1f(u.dpr, ratio);
    gl.uniform1f(u.kind, KINDS.indexOf(look.kind));
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    context.drawImage(this.canvas, 0, this.canvas.height - h, w, h, 0, 0, w, h);
    picture.dirty = false;
  }
}
