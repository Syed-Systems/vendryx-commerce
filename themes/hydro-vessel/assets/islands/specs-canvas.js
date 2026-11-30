(function () {
  "use strict";

  var canvas = document.querySelector("[data-hv-specs-canvas]");
  if (!canvas) return;

  var ctx = canvas.getContext("2d");
  if (!ctx) return;

  var rootEl = document.querySelector("[data-vessel-mode]") || document.documentElement;
  var prefersReduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  var angle = 0.35;
  var baseSpeed = 0.0085;
  var hoverBoost = 0;
  var rafId = 0;
  var isVisible = true;

  var probeEl = document.createElement("span");
  probeEl.className = "hv-probe";
  probeEl.setAttribute("aria-hidden", "true");
  rootEl.appendChild(probeEl);

  function readCssColor(varName) {
    probeEl.style.setProperty("color", "var(" + varName + ")");
    return getComputedStyle(probeEl).getPropertyValue("color") || "currentColor";
  }

  var outerRings = [
    { y: -0.92, r: 0.44 },
    { y: -0.82, r: 0.48 },
    { y: 0.25, r: 0.48 },
    { y: 0.44, r: 0.36 },
    { y: 0.56, r: 0.34 },
    { y: 0.62, r: 0.37 },
    { y: 0.74, r: 0.37 },
    { y: 0.86, r: 0.24 },
    { y: 0.98, r: 0.24 },
  ];

  var innerRings = [
    { y: -0.78, r: 0.39 },
    { y: 0.22, r: 0.39 },
    { y: 0.42, r: 0.3 },
  ];

  var mainStroke = readCssColor("--hv-text-primary");
  var accentStroke = readCssColor("--hv-accent");

  function refreshPalette() {
    mainStroke = readCssColor("--hv-text-primary");
    accentStroke = readCssColor("--hv-accent");
  }

  function resize() {
    var dpr = Math.min(window.devicePixelRatio || 1, 2);
    var rect = canvas.getBoundingClientRect();
    var w = Math.max(200, Math.floor((rect.width || canvas.clientWidth || 440) * dpr));
    var h = Math.max(200, Math.floor((rect.height || canvas.clientHeight || 300) * dpr));
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
  }

  var parent = canvas.parentElement;
  if (parent) {
    parent.addEventListener("pointerenter", function () {
      hoverBoost = 0.018;
    });
    parent.addEventListener("pointerleave", function () {
      hoverBoost = 0;
    });
  }

  function renderOnce(advance) {
    resize();
    var w = canvas.width;
    var h = canvas.height;
    ctx.clearRect(0, 0, w, h);

    var isDark = rootEl.getAttribute("data-vessel-mode") === "dark";
    var alphaMain = isDark ? 0.38 : 0.34;
    var alphaInner = isDark ? 0.48 : 0.42;
    var alphaAccent = 0.95;

    var cx = w * 0.72;
    var cy = h * 0.47;
    var scaleY = Math.min(w, h) * 0.4;
    var scaleX = scaleY * 0.82;

    if (advance && !prefersReduced) {
      angle += baseSpeed + hoverBoost;
    }

    ctx.lineWidth = Math.max(1.3, w / 420);

    for (var i = 0; i < outerRings.length; i++) {
      var ring = outerRings[i];
      var isCollar = i === 4 || i === 5;
      ctx.save();
      ctx.globalAlpha = isCollar ? alphaAccent : alphaMain;
      ctx.strokeStyle = isCollar ? accentStroke : mainStroke;
      ctx.beginPath();
      ctx.ellipse(cx, cy - ring.y * scaleY, ring.r * scaleX, ring.r * scaleX * 0.22, 0, 0, Math.PI * 2);
      ctx.stroke();
      ctx.restore();
    }

    ctx.save();
    ctx.setLineDash([4, 4]);
    ctx.globalAlpha = alphaInner;
    ctx.strokeStyle = accentStroke;
    for (var j = 0; j < innerRings.length; j++) {
      var inner = innerRings[j];
      ctx.beginPath();
      ctx.ellipse(cx, cy - inner.y * scaleY, inner.r * scaleX, inner.r * scaleX * 0.22, 0, 0, Math.PI * 2);
      ctx.stroke();
    }
    ctx.restore();

    var meridians = 12;
    for (var m = 0; m < meridians; m++) {
      var theta = angle + (m * Math.PI * 2) / meridians;
      var cosT = Math.cos(theta);
      var sinT = Math.sin(theta);
      var isAccentMeridian = m % 3 === 0;
      ctx.save();
      ctx.globalAlpha = isAccentMeridian ? alphaAccent : alphaMain;
      ctx.strokeStyle = isAccentMeridian ? accentStroke : mainStroke;
      ctx.beginPath();
      for (var k = 0; k < outerRings.length; k++) {
        var r = outerRings[k];
        var px = cx + cosT * r.r * scaleX;
        var py = cy - r.y * scaleY + sinT * r.r * scaleX * 0.22;
        if (k === 0) ctx.moveTo(px, py);
        else ctx.lineTo(px, py);
      }
      ctx.stroke();
      ctx.restore();
    }
  }

  function drawLoop() {
    if (!isVisible || prefersReduced) return;
    renderOnce(true);
    rafId = requestAnimationFrame(drawLoop);
  }

  window.addEventListener("resize", function () {
    renderOnce(false);
  }, { passive: true });

  window.addEventListener("hv:modechange", function () {
    refreshPalette();
    renderOnce(false);
  });

  if ("IntersectionObserver" in window) {
    var observer = new IntersectionObserver(
      function (entries) {
        var visibleNow = entries[0] ? entries[0].isIntersecting : true;
        if (visibleNow && !isVisible) {
          isVisible = true;
          if (!prefersReduced) rafId = requestAnimationFrame(drawLoop);
        } else if (!visibleNow) {
          isVisible = false;
        }
      },
      { threshold: 0.02 }
    );
    observer.observe(canvas);
  }

  renderOnce(false);
  if (!prefersReduced) {
    rafId = requestAnimationFrame(drawLoop);
  }

  window.addEventListener("pagehide", function () {
    cancelAnimationFrame(rafId);
  });
})();
