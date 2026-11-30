(function () {
  "use strict";

  var rootEl = document.querySelector("[data-vessel-mode]");
  var toggleBtn = document.querySelector("[data-hv-mode-toggle]");

  if (rootEl && toggleBtn) {
    var moonIcon = toggleBtn.querySelector("[data-hv-icon-moon]");
    var sunIcon = toggleBtn.querySelector("[data-hv-icon-sun]");

    function applyMode(mode) {
      var isDark = mode === "dark";
      rootEl.setAttribute("data-vessel-mode", isDark ? "dark" : "light");
      toggleBtn.setAttribute("aria-pressed", isDark ? "true" : "false");
      if (moonIcon) moonIcon.hidden = isDark;
      if (sunIcon) sunIcon.hidden = !isDark;
      window.dispatchEvent(new CustomEvent("hv:modechange", { detail: { mode: mode } }));
    }

    try {
      var saved = window.sessionStorage.getItem("hv-vessel-mode");
      if (saved === "dark" || saved === "light") {
        applyMode(saved);
      }
    } catch (_err) {
      // Ignore storage access restrictions
    }

    toggleBtn.addEventListener("click", function () {
      var current = rootEl.getAttribute("data-vessel-mode") === "dark" ? "dark" : "light";
      var next = current === "dark" ? "light" : "dark";
      applyMode(next);
      try {
        window.sessionStorage.setItem("hv-vessel-mode", next);
      } catch (_err) {
        // Ignore storage access restrictions
      }
    });
  }

  var stage = document.querySelector("[data-hv-tilt-stage]");
  var card = document.querySelector("[data-hv-tilt-card]");
  var prefersReduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  if (stage && card && !prefersReduced) {
    var targetX = 0;
    var targetY = 0;
    var curX = 0;
    var curY = 0;
    var velX = 0;
    var velY = 0;
    var rafId = 0;

    function tick() {
      var ax = (targetX - curX) * 0.08;
      var ay = (targetY - curY) * 0.08;
      velX = (velX + ax) * 0.82;
      velY = (velY + ay) * 0.82;
      curX += velX;
      curY += velY;
      card.style.transform =
        "rotateX(" + curX.toFixed(2) + "deg) rotateY(" + curY.toFixed(2) + "deg)";
      if (
        Math.abs(targetX - curX) > 0.02 ||
        Math.abs(targetY - curY) > 0.02 ||
        Math.abs(velX) > 0.02 ||
        Math.abs(velY) > 0.02
      ) {
        rafId = requestAnimationFrame(tick);
      } else {
        rafId = 0;
      }
    }

    function ensureTick() {
      if (!rafId) rafId = requestAnimationFrame(tick);
    }

    stage.addEventListener("pointermove", function (e) {
      var rect = stage.getBoundingClientRect();
      if (!rect.width || !rect.height) return;
      var nx = ((e.clientX - rect.left) / rect.width - 0.5) * 2;
      var ny = ((e.clientY - rect.top) / rect.height - 0.5) * 2;
      targetY = nx * 12;
      targetX = -ny * 8;
      ensureTick();
    });

    stage.addEventListener("pointerleave", function () {
      targetX = 0;
      targetY = 0;
      ensureTick();
    });
  }
})();
