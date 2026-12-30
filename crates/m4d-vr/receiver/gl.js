const REPROJ_VS = `#version 300 es
out vec2 vUv;
void main() {
  vec2 p = vec2((gl_VertexID & 1) * 2, (gl_VertexID & 2));
  vUv = p;
  gl_Position = vec4(p * 2.0 - 1.0, 0.9999, 1.0);
}`;

const REPROJ_FS = `#version 300 es
precision highp float;
in vec2 vUv;
out vec4 fragColor;
uniform sampler2D uStereoTex, uAlphaTex;
uniform int uEye, uPassthrough, uHasAlphaTex;
uniform vec4 uCurTan, uSrcTan;
uniform mat3 uReproj;
uniform vec2 uFovCenter, uVisScale;
uniform float uFovStrength, uFovOverscan;

vec2 forwardFoveate(vec2 ndc, vec2 center, float k) {
  if (k <= 0.001) return ndc;
  vec2 d = ndc - center, s = sign(d), a = abs(d);
  vec2 maxD = max(vec2(1.0) - s * center, vec2(0.05));
  return center + s * (log(1.0 + k * clamp(a / maxD, 0.0, 1.0)) / log(1.0 + k)) * maxD;
}

void main() {
  vec2 ndc = vUv * 2.0 - 1.0;
  float tx = 0.5 * ((uCurTan.y - uCurTan.x) * ndc.x + (uCurTan.y + uCurTan.x));
  float ty = 0.5 * ((uCurTan.w - uCurTan.z) * ndc.y + (uCurTan.w + uCurTan.z));
  vec3 dir = uReproj * normalize(vec3(tx, ty, -1.0));
  if (dir.z >= -1e-4) { fragColor = vec4(0.0, 0.0, 0.0, uPassthrough == 0 ? 1.0 : 0.0); return; }
  vec4 ovTan = uSrcTan * uFovOverscan;
  float sndcX = (2.0 * (dir.x / -dir.z) - (ovTan.y + ovTan.x)) / max(ovTan.y - ovTan.x, 1e-5);
  float sndcY = (2.0 * (dir.y / -dir.z) - (ovTan.w + ovTan.z)) / max(ovTan.w - ovTan.z, 1e-5);
  if (abs(sndcX) > 1.0 || abs(sndcY) > 1.0) { fragColor = vec4(0.0, 0.0, 0.0, uPassthrough == 0 ? 1.0 : 0.0); return; }
  vec2 wNdc = forwardFoveate(vec2(sndcX, sndcY), uFovCenter, uFovStrength);
  vec2 eyeUv = vec2(wNdc.x * 0.5 + 0.5, 0.5 - wNdc.y * 0.5);
  vec2 rawUv = vec2((float(uEye) + clamp(eyeUv.x, 0.001, 0.999)) * 0.5, clamp(eyeUv.y, 0.001, 0.999));
  vec4 texel = texture(uStereoTex, rawUv * uVisScale);
  float a = uPassthrough == 0 ? 1.0 : (uHasAlphaTex != 0 ? texture(uAlphaTex, rawUv).r : texel.a);
  fragColor = vec4(texel.rgb, a);
}`;

const MESH_VS = `#version 300 es
layout(location = 0) in vec3 aPos;
layout(location = 1) in vec3 aNorm;
uniform mat4 uMvp;
uniform mat3 uNormMat;
out vec3 vNorm;
void main() { vNorm = normalize(uNormMat * aNorm); gl_Position = uMvp * vec4(aPos, 1.0); }`;

const MESH_FS = `#version 300 es
precision highp float;
in vec3 vNorm;
out vec4 fragColor;
uniform vec4 uColor;
void main() {
  float ndl = max(dot(normalize(vNorm), normalize(vec3(0.3, 0.85, 0.45))), 0.0);
  fragColor = vec4(uColor.rgb * (0.28 + 0.72 * ndl) * uColor.a, uColor.a);
}`;

const QUAD_VS = `#version 300 es
uniform mat4 uMvp;
uniform vec2 uHalfSize;
out vec2 vUv;
void main() {
  vec2 c = vec2((gl_VertexID == 1 || gl_VertexID == 2 || gl_VertexID == 4) ? 1.0 : -1.0,
                (gl_VertexID == 2 || gl_VertexID == 4 || gl_VertexID == 5) ? 1.0 : -1.0);
  vUv = vec2(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
  gl_Position = uMvp * vec4(c * uHalfSize, 0.0, 1.0);
}`;

const QUAD_FS = `#version 300 es
precision highp float;
in vec2 vUv;
out vec4 fragColor;
uniform sampler2D uMenuTex;
void main() { fragColor = texture(uMenuTex, vUv); }`;

const ID3 = new Float32Array([1, 0, 0, 0, 1, 0, 0, 0, 1]);

function link(gl, vsSrc, fsSrc) {
  const mk = (t, src) => {
    const s = gl.createShader(t);
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
      const log = gl.getShaderInfoLog(s) || "shader compile failed";
      gl.deleteShader(s);
      throw new Error(log);
    }
    return s;
  };
  const vs = mk(gl.VERTEX_SHADER, vsSrc);
  let fs;
  try {
    fs = mk(gl.FRAGMENT_SHADER, fsSrc);
  } catch (err) {
    gl.deleteShader(vs);
    throw err;
  }
  const p = gl.createProgram();
  gl.attachShader(p, vs); gl.attachShader(p, fs); gl.linkProgram(p);
  gl.deleteShader(vs); gl.deleteShader(fs);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
    const log = gl.getProgramInfoLog(p) || "program link failed";
    gl.deleteProgram(p);
    throw new Error(log);
  }
  return p;
}

function quatToMat3([x, y, z, w]) {
  const xx = x * x, yy = y * y, zz = z * z, xy = x * y, xz = x * z, yz = y * z, wx = w * x, wy = w * y, wz = w * z;
  return new Float32Array([
    1 - 2 * (yy + zz), 2 * (xy + wz), 2 * (xz - wy),
    2 * (xy - wz), 1 - 2 * (xx + zz), 2 * (yz + wx),
    2 * (xz + wy), 2 * (yz - wx), 1 - 2 * (xx + yy),
  ]);
}

function mat3Mul(a, b) {
  const o = new Float32Array(9);
  for (let c = 0; c < 3; c++) for (let r = 0; r < 3; r++) {
    o[c * 3 + r] = a[r] * b[c * 3] + a[3 + r] * b[c * 3 + 1] + a[6 + r] * b[c * 3 + 2];
  }
  return o;
}

const mat3T = (a) => new Float32Array([a[0], a[3], a[6], a[1], a[4], a[7], a[2], a[5], a[8]]);

function mat4Mul(a, b) {
  const o = new Float32Array(16);
  for (let c = 0; c < 4; c++) for (let r = 0; r < 4; r++) {
    let s = 0; for (let k = 0; k < 4; k++) s += a[k * 4 + r] * b[c * 4 + k]; o[c * 4 + r] = s;
  }
  return o;
}

function composeMat4(pos, rot, s = [1, 1, 1]) {
  const m = quatToMat3(rot);
  return new Float32Array([
    m[0] * s[0], m[1] * s[0], m[2] * s[0], 0, m[3] * s[1], m[4] * s[1], m[5] * s[1], 0,
    m[6] * s[2], m[7] * s[2], m[8] * s[2], 0, pos[0], pos[1], pos[2], 1,
  ]);
}

function uploadIndexedMesh(gl, verts, indices) {
  const vao = gl.createVertexArray(), vbo = gl.createBuffer(), ibo = gl.createBuffer();
  gl.bindVertexArray(vao);
  gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
  gl.bufferData(gl.ARRAY_BUFFER, verts, gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 24, 0);
  gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 24, 12);
  gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ibo);
  gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, indices, gl.STATIC_DRAW);
  gl.bindVertexArray(null);
  return { vao, vbo, ibo, count: indices.length };
}

function buildUnitSphere(gl) {
  const verts = [], idx = [], lat = 10, lon = 16;
  for (let i = 0; i <= lat; i++) {
    const th = (Math.PI * i) / lat;
    for (let j = 0; j < lon; j++) {
      const ph = (2 * Math.PI * j) / lon;
      const nx = Math.sin(th) * Math.cos(ph), ny = Math.cos(th), nz = Math.sin(th) * Math.sin(ph);
      verts.push(nx, ny, nz, nx, ny, nz);
    }
  }
  for (let i = 0; i < lat; i++) for (let j = 0; j < lon; j++) {
    const jn = (j + 1) % lon, a = i * lon + j, b = i * lon + jn, c = (i + 1) * lon + j, d = (i + 1) * lon + jn;
    idx.push(a, c, d, a, d, b);
  }
  return uploadIndexedMesh(gl, new Float32Array(verts), new Uint16Array(idx));
}

export class XrGlRenderer {
  constructor(gl) {
    this.gl = gl;
    this.reprojProg = link(gl, REPROJ_VS, REPROJ_FS);
    this.meshProg = link(gl, MESH_VS, MESH_FS);
    this.quadProg = link(gl, QUAD_VS, QUAD_FS);
    const u = (p, names) => Object.fromEntries(names.map((n) => [n, gl.getUniformLocation(p, n)]));
    this.uReproj = u(this.reprojProg, [
      "uStereoTex", "uAlphaTex", "uEye", "uPassthrough", "uHasAlphaTex",
      "uCurTan", "uSrcTan", "uReproj", "uFovCenter", "uFovStrength", "uFovOverscan", "uVisScale",
    ]);
    this.uMesh = u(this.meshProg, ["uMvp", "uNormMat", "uColor"]);
    this.uQuad = u(this.quadProg, ["uMenuTex", "uMvp", "uHalfSize"]);
    this.emptyVao = gl.createVertexArray();
    this.sphereMesh = buildUnitSphere(gl);
    this.ctrlMeshes = [null, null];
    this.laserVao = gl.createVertexArray();
    this.laserVbo = gl.createBuffer();
    gl.bindVertexArray(this.laserVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.laserVbo);
    gl.bufferData(gl.ARRAY_BUFFER, 48, gl.DYNAMIC_DRAW);
    gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 24, 0);
    gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 3, gl.FLOAT, false, 24, 12);
    gl.bindVertexArray(null);

    this.stereoTex = this.makeTex(gl.LINEAR, gl.LINEAR);
    this.alphaTex = this.makeTex(gl.LINEAR, gl.LINEAR);
    this.menuTex = this.makeTex(gl.LINEAR_MIPMAP_LINEAR, gl.LINEAR);
    const ext = gl.getExtension("EXT_texture_filter_anisotropic") || gl.getExtension("WEBKIT_EXT_texture_filter_anisotropic");
    if (ext) {
      gl.bindTexture(gl.TEXTURE_2D, this.menuTex);
      gl.texParameterf(gl.TEXTURE_2D, ext.TEXTURE_MAX_ANISOTROPY_EXT, Math.min(gl.getParameter(ext.MAX_TEXTURE_MAX_ANISOTROPY_EXT) || 8, 16));
    }
    this.hasStereo = false; this.hasAlphaTex = false; this.hasMenu = false;
    this.stereoMeta = null; this.visScale = [1, 1];
    this.disposed = false;
    this.loadControllerMeshes();
  }

  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    const gl = this.gl;
    for (const p of [this.reprojProg, this.meshProg, this.quadProg]) gl.deleteProgram(p);
    for (const t of [this.stereoTex, this.alphaTex, this.menuTex]) gl.deleteTexture(t);
    gl.deleteVertexArray(this.emptyVao); gl.deleteVertexArray(this.laserVao); gl.deleteBuffer(this.laserVbo);
    for (const m of [this.sphereMesh, ...this.ctrlMeshes]) {
      if (m) { gl.deleteVertexArray(m.vao); gl.deleteBuffer(m.vbo); gl.deleteBuffer(m.ibo); }
    }
  }

  makeTex(minF, magF) {
    const gl = this.gl, t = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, t);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, minF);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, magF);
    return t;
  }

  async loadControllerMeshes() {
    try {
      const resp = await fetch("/controllers.bin");
      if (!resp.ok || this.disposed) return;
      const buf = await resp.arrayBuffer();
      if (this.disposed) return;
      const dv = new DataView(buf);
      if (buf.byteLength < 24 || dv.getUint32(0, true) !== 0x4d43344d) return;
      const lv = dv.getUint32(8, true), li = dv.getUint32(12, true);
      const rv = dv.getUint32(16, true), ri = dv.getUint32(20, true);
      let o = 24;
      const lV = new Float32Array(buf, o, lv * 6); o += lv * 24;
      const lI = new Uint16Array(buf, o, li); o += li * 2;
      if (o % 4) o += 4 - (o % 4);
      const rV = new Float32Array(buf, o, rv * 6); o += rv * 24;
      const rI = new Uint16Array(buf, o, ri);
      if (this.disposed) return;
      this.ctrlMeshes[0] = uploadIndexedMesh(this.gl, lV, lI);
      this.ctrlMeshes[1] = uploadIndexedMesh(this.gl, rV, rI);
    } catch (_) {}
  }

  uploadStereo({ meta, rgba, videoFrame, alpha }) {
    if (this.disposed) return;
    const gl = this.gl, w = meta.eyeWidth * 2, h = meta.eyeHeight;
    gl.bindTexture(gl.TEXTURE_2D, this.stereoTex);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
    if (videoFrame) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, videoFrame);
      const tw = videoFrame.displayWidth || (videoFrame.visibleRect ? videoFrame.visibleRect.width : w) || w;
      const th = videoFrame.displayHeight || (videoFrame.visibleRect ? videoFrame.visibleRect.height : h) || h;
      this.visScale = [Math.min(1, w / Math.max(tw, 1)), Math.min(1, h / Math.max(th, 1))];
    } else if (rgba) {
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
      this.visScale = [1, 1];
    }
    this.hasAlphaTex = Boolean(alpha);
    if (alpha) {
      gl.bindTexture(gl.TEXTURE_2D, this.alphaTex);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, w, h, 0, gl.RED, gl.UNSIGNED_BYTE, alpha);
    }
    this.stereoMeta = meta;
    this.hasStereo = true;
  }

  uploadMenu({ width, height, rgba }) {
    if (this.disposed) return;
    const gl = this.gl;
    gl.bindTexture(gl.TEXTURE_2D, this.menuTex);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
    gl.generateMipmap(gl.TEXTURE_2D);
    this.hasMenu = true;
  }

  renderEye(eyeIdx, curEye, viewMat, projMat, hands, overlay, isAr) {
    if (this.disposed) return;
    const gl = this.gl, vp = mat4Mul(projMat, viewMat);
    if (this.hasStereo && this.stereoMeta) {
      const m = this.stereoMeta, srcEye = m.sourceEyes[eyeIdx], ur = this.uReproj;
      const reproj = mat3Mul(mat3T(quatToMat3(srcEye.rot)), quatToMat3(curEye.rot));
      gl.disable(gl.DEPTH_TEST); gl.depthMask(false); gl.disable(gl.BLEND);
      gl.useProgram(this.reprojProg);
      gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, this.stereoTex); gl.uniform1i(ur.uStereoTex, 0);
      gl.activeTexture(gl.TEXTURE1); gl.bindTexture(gl.TEXTURE_2D, this.alphaTex); gl.uniform1i(ur.uAlphaTex, 1);
      gl.uniform1i(ur.uEye, eyeIdx);
      gl.uniform1i(ur.uPassthrough, isAr && m.passthrough ? 1 : 0);
      gl.uniform1i(ur.uHasAlphaTex, this.hasAlphaTex ? 1 : 0);
      gl.uniform4f(ur.uCurTan, curEye.tanLeft, curEye.tanRight, curEye.tanBottom, curEye.tanTop);
      gl.uniform4f(ur.uSrcTan, srcEye.tanLeft, srcEye.tanRight, srcEye.tanBottom, srcEye.tanTop);
      gl.uniformMatrix3fv(ur.uReproj, false, reproj);
      gl.uniform2f(ur.uFovCenter, m.fovCenters[eyeIdx][0], m.fovCenters[eyeIdx][1]);
      gl.uniform1f(ur.uFovStrength, m.foveated ? m.fovStrength : 0.0);
      gl.uniform1f(ur.uFovOverscan, m.fovOverscan || 1.0);
      gl.uniform2f(ur.uVisScale, this.visScale[0], this.visScale[1]);
      gl.bindVertexArray(this.emptyVao); gl.drawArrays(gl.TRIANGLES, 0, 3);
    }

    gl.enable(gl.DEPTH_TEST); gl.depthMask(true); gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);

    for (let h = 0; h < 2; h++) {
      if (hands[h].connected && this.ctrlMeshes[h]) {
        this.drawMesh(this.ctrlMeshes[h], vp, composeMat4(hands[h].gripPos, hands[h].gripRot), quatToMat3(hands[h].gripRot), [0.22, 0.25, 0.30, 1.0]);
      }
    }
    if (!overlay) return;
    if (overlay.menuVisible && this.hasMenu) {
      gl.useProgram(this.quadProg);
      gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, this.menuTex);
      gl.uniform1i(this.uQuad.uMenuTex, 0);
      gl.uniformMatrix4fv(this.uQuad.uMvp, false, mat4Mul(vp, composeMat4(overlay.menuPos, overlay.menuRot)));
      gl.uniform2f(this.uQuad.uHalfSize, overlay.menuSize[0] * 0.5, overlay.menuSize[1] * 0.5);
      gl.bindVertexArray(this.emptyVao); gl.drawArrays(gl.TRIANGLES, 0, 6);
    }
    if (overlay.laserActive) {
      const ld = new Float32Array([...overlay.laserOrigin, 0, 1, 0, ...overlay.laserHit, 0, 1, 0]);
      gl.useProgram(this.meshProg);
      gl.uniformMatrix4fv(this.uMesh.uMvp, false, vp);
      gl.uniformMatrix3fv(this.uMesh.uNormMat, false, ID3);
      gl.uniform4f(this.uMesh.uColor, 0.35, 0.85, 1.0, 1.0);
      gl.bindVertexArray(this.laserVao); gl.bindBuffer(gl.ARRAY_BUFFER, this.laserVbo);
      gl.bufferSubData(gl.ARRAY_BUFFER, 0, ld); gl.drawArrays(gl.LINES, 0, 2);
      if (overlay.laserHitValid) {
        this.drawMesh(this.sphereMesh, vp, composeMat4(overlay.laserHit, [0, 0, 0, 1], [0.005, 0.005, 0.005]), ID3, [0.4, 0.95, 1.0, 1.0]);
      }
    }
    for (const ind of [overlay.leftIndicator, overlay.rightIndicator, overlay.labelIndicator, overlay.ceilingLight]) {
      if (ind && ind.visible && ind.radius > 0) {
        const r = ind.radius;
        this.drawMesh(this.sphereMesh, vp, composeMat4(ind.pos, [0, 0, 0, 1], [r, r, r]), ID3, ind.color);
      }
    }
  }

  drawMesh(mesh, vp, model, normMat, c) {
    const gl = this.gl;
    gl.useProgram(this.meshProg);
    gl.uniformMatrix4fv(this.uMesh.uMvp, false, mat4Mul(vp, model));
    gl.uniformMatrix3fv(this.uMesh.uNormMat, false, normMat);
    gl.uniform4f(this.uMesh.uColor, c[0], c[1], c[2], c[3]);
    gl.bindVertexArray(mesh.vao);
    gl.drawElements(gl.TRIANGLES, mesh.count, gl.UNSIGNED_SHORT, 0);
  }
}
