(function () {
  "use strict";

  var canvas = document.querySelector("[data-hv-hero-canvas]");
  if (!canvas) return;

  var rootEl = document.querySelector("[data-vessel-mode]") || document.documentElement;
  var gl = canvas.getContext("webgl2", {
    alpha: false,
    antialias: false,
    powerPreference: "low-power",
  });

  if (!gl) {
    canvas.setAttribute("data-webgl", "unavailable");
    return;
  }

  var colorCanvas = document.createElement("canvas");
  colorCanvas.width = 1;
  colorCanvas.height = 1;
  var colorCtx = colorCanvas.getContext("2d", { willReadFrequently: true });

  var probeEl = document.createElement("span");
  probeEl.className = "hv-probe";
  probeEl.setAttribute("aria-hidden", "true");
  rootEl.appendChild(probeEl);

  function readCssVec3(varName, fallbackVec) {
    if (!colorCtx) return fallbackVec;
    probeEl.style.setProperty("color", "var(" + varName + ")");
    var computed = getComputedStyle(probeEl).getPropertyValue("color");
    if (!computed) return fallbackVec;
    colorCtx.clearRect(0, 0, 1, 1);
    colorCtx.fillStyle = computed;
    colorCtx.fillRect(0, 0, 1, 1);
    var d = colorCtx.getImageData(0, 0, 1, 1).data;
    return [d[0] / 255, d[1] / 255, d[2] / 255];
  }

  var isSoftwareGl = (function () {
    try {
      var ext = gl.getExtension("WEBGL_debug_renderer_info");
      var param = ext ? ext.UNMASKED_RENDERER_WEBGL : gl.RENDERER;
      var rendererStr = String(gl.getParameter(param) || "");
      return /SwiftShader|llvmpipe|softpipe|Software|Basic Render/i.test(rendererStr);
    } catch (_err) {
      return false;
    }
  })();

  var vsSource = [
    "#version 300 es",
    "in vec2 a_pos;",
    "out vec2 v_uv;",
    "void main() {",
    "  v_uv = a_pos * 0.5 + 0.5;",
    "  gl_Position = vec4(a_pos, 0.0, 1.0);",
    "}",
  ].join("\n");

  var fsSource = [
    "#version 300 es",
    "precision highp float;",
    "in vec2 v_uv;",
    "out vec4 outColor;",
    "uniform float u_time;",
    "uniform vec2 u_mouse;",
    "uniform vec2 u_res;",
    "uniform float u_isDark;",
    "uniform vec3 u_bg;",
    "uniform vec3 u_accent;",
    "float hash(vec2 p) {",
    "  return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453123);",
    "}",
    "float noise(vec2 p) {",
    "  vec2 i = floor(p);",
    "  vec2 f = fract(p);",
    "  f = f * f * (3.0 - 2.0 * f);",
    "  float a = hash(i);",
    "  float b = hash(i + vec2(1.0, 0.0));",
    "  float c = hash(i + vec2(0.0, 1.0));",
    "  float d = hash(i + vec2(1.0, 1.0));",
    "  return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);",
    "}",
    "void main() {",
    "  vec2 uv = v_uv;",
    "  float aspect = u_res.x / max(u_res.y, 1.0);",
    "  vec2 p = (uv - 0.5) * vec2(aspect, 1.0);",
    "  float n1 = noise(p * 2.4 + vec2(u_time * 0.04, -u_time * 0.025));",
    "  float n2 = noise(p * 5.2 - vec2(u_time * 0.03, u_time * 0.02));",
    "  float elev = n1 * 0.65 + n2 * 0.35;",
    "  float contour = abs(fract(elev * 9.0) - 0.5);",
    "  float line = smoothstep(0.47, 0.495, contour);",
    "  vec2 mPos = (u_mouse - 0.5) * vec2(aspect, 1.0);",
    "  float dist = length(p - mPos);",
    "  float glow = exp(-dist * dist * 2.4);",
    "  vec3 col = u_bg;",
    "  col = mix(col, u_accent, glow * (u_isDark > 0.5 ? 0.26 : 0.14));",
    "  col += u_accent * line * (u_isDark > 0.5 ? 0.09 : 0.065);",
    "  outColor = vec4(col, 1.0);",
    "}",
  ].join("\n");

  function compileShader(type, src) {
    var sh = gl.createShader(type);
    if (!sh) return null;
    gl.shaderSource(sh, src);
    gl.compileShader(sh);
    if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
      gl.deleteShader(sh);
      return null;
    }
    return sh;
  }

  var prog = gl.createProgram();
  var vs = compileShader(gl.VERTEX_SHADER, vsSource);
  var fs = compileShader(gl.FRAGMENT_SHADER, fsSource);
  if (!prog || !vs || !fs) {
    if (vs) gl.deleteShader(vs);
    if (fs) gl.deleteShader(fs);
    if (prog) gl.deleteProgram(prog);
    canvas.setAttribute("data-webgl", "unavailable");
    return;
  }

  gl.attachShader(prog, vs);
  gl.attachShader(prog, fs);
  gl.linkProgram(prog);
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
    gl.deleteShader(vs);
    gl.deleteShader(fs);
    gl.deleteProgram(prog);
    canvas.setAttribute("data-webgl", "unavailable");
    return;
  }

  var buf = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, buf);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);

  var aPos = gl.getAttribLocation(prog, "a_pos");
  var uTime = gl.getUniformLocation(prog, "u_time");
  var uMouse = gl.getUniformLocation(prog, "u_mouse");
  var uRes = gl.getUniformLocation(prog, "u_res");
  var uIsDark = gl.getUniformLocation(prog, "u_isDark");
  var uBg = gl.getUniformLocation(prog, "u_bg");
  var uAccent = gl.getUniformLocation(prog, "u_accent");

  var mouseX = 0.72;
  var mouseY = 0.5;
  var targetX = 0.72;
  var targetY = 0.5;
  var rafId = 0;
  var timerId = 0;
  var isVisible = true;
  var cachedBg = [0.953, 0.965, 0.957];
  var cachedAccent = [0.239, 0.341, 0.251];

  function refreshPalette() {
    cachedBg = readCssVec3("--hv-bg", cachedBg);
    cachedAccent = readCssVec3("--hv-accent", cachedAccent);
  }

  function resize() {
    var dpr = isSoftwareGl ? 1 : Math.min(window.devicePixelRatio || 1, 2);
    var w = Math.max(1, Math.floor(canvas.clientWidth * dpr));
    var h = Math.max(1, Math.floor(canvas.clientHeight * dpr));
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
  }

  function onPointerMove(e) {
    var rect = canvas.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    targetX = (e.clientX - rect.left) / rect.width;
    targetY = 1.0 - (e.clientY - rect.top) / rect.height;
  }

  var prefersReduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  var start = performance.now();

  function scheduleNext() {
    if (isSoftwareGl) {
      timerId = window.setTimeout(function () {
        rafId = requestAnimationFrame(drawFrame);
      }, 120);
    } else {
      rafId = requestAnimationFrame(drawFrame);
    }
  }

  function drawFrame(now) {
    resize();
    mouseX += (targetX - mouseX) * 0.08;
    mouseY += (targetY - mouseY) * 0.08;
    var isDark = rootEl.getAttribute("data-vessel-mode") === "dark" ? 1.0 : 0.0;
    var t = prefersReduced ? 0.0 : (now - start) * 0.001;

    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.useProgram(prog);
    gl.enableVertexAttribArray(aPos);
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.vertexAttribPointer(aPos, 2, gl.FLOAT, false, 0, 0);
    gl.uniform1f(uTime, t);
    gl.uniform2f(uMouse, mouseX, mouseY);
    gl.uniform2f(uRes, canvas.width, canvas.height);
    gl.uniform1f(uIsDark, isDark);
    gl.uniform3f(uBg, cachedBg[0], cachedBg[1], cachedBg[2]);
    gl.uniform3f(uAccent, cachedAccent[0], cachedAccent[1], cachedAccent[2]);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);

    if (!prefersReduced && isVisible) {
      scheduleNext();
    }
  }

  if ("IntersectionObserver" in window) {
    var observer = new IntersectionObserver(
      function (entries) {
        var visibleNow = entries[0] ? entries[0].isIntersecting : true;
        if (visibleNow && !isVisible) {
          isVisible = true;
          scheduleNext();
        } else {
          isVisible = visibleNow;
        }
      },
      { threshold: 0.05 }
    );
    observer.observe(canvas);
  }

  window.addEventListener("pointermove", onPointerMove, { passive: true });
  window.addEventListener("resize", function () {
    resize();
    if (prefersReduced) {
      drawFrame(performance.now());
    }
  }, { passive: true });
  window.addEventListener("hv:modechange", function () {
    refreshPalette();
    if (prefersReduced || !isVisible) {
      drawFrame(performance.now());
    }
  });

  refreshPalette();
  resize();
  rafId = requestAnimationFrame(drawFrame);

  window.addEventListener("pagehide", function () {
    cancelAnimationFrame(rafId);
    window.clearTimeout(timerId);
  });
})();
