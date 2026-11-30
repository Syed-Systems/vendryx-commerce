(function () {
  "use strict";

  // 1. 4-Stage Atelier Craft Showcase switcher
  var showcaseRoot = document.querySelector("[data-mc-showcase]");
  if (showcaseRoot) {
    var frames = Array.prototype.slice.call(
      showcaseRoot.querySelectorAll("[data-mc-frame]")
    );
    var stageBtns = Array.prototype.slice.call(
      showcaseRoot.querySelectorAll("[data-mc-stage-btn]")
    );
    var numeralEl = showcaseRoot.querySelector("[data-mc-stage-numeral]");
    var titleEl = showcaseRoot.querySelector("[data-mc-stage-title]");
    var subEl = showcaseRoot.querySelector("[data-mc-stage-sub]");

    var selectStage = function (idx) {
      frames.forEach(function (frame, i) {
        if (i === idx) {
          frame.classList.add("is-active");
        } else {
          frame.classList.remove("is-active");
        }
      });

      stageBtns.forEach(function (btn, i) {
        var active = i === idx;
        btn.classList.toggle("is-active", active);
        btn.setAttribute("aria-selected", active ? "true" : "false");
        if (active) {
          if (numeralEl) numeralEl.textContent = btn.getAttribute("data-numeral") || "";
          if (titleEl) titleEl.textContent = btn.getAttribute("data-title") || "";
          if (subEl) subEl.textContent = btn.getAttribute("data-sub") || "";
        }
      });
    };

    stageBtns.forEach(function (btn, idx) {
      btn.addEventListener("click", function () {
        selectStage(idx);
      });
    });
  }

  // 2. Interactive Patina Evolution Comparison Slider
  var patinaSection = document.querySelector("[data-mc-patina-section]");
  if (patinaSection) {
    var slider = patinaSection.querySelector("[data-mc-patina]");
    var presetBtns = Array.prototype.slice.call(
      patinaSection.querySelectorAll("[data-mc-patina-preset]")
    );
    var splitPct = 50;
    var activePointerId = null;

    var applySplit = function (pct, animate) {
      splitPct = Math.max(0, Math.min(100, pct));
      if (!slider) return;
      slider.classList.toggle("is-animating", Boolean(animate));
      slider.style.setProperty("--mc-patina-split", splitPct + "%");
      slider.setAttribute("aria-valuenow", String(Math.round(splitPct)));

      presetBtns.forEach(function (btn) {
        var target = Number(btn.getAttribute("data-mc-patina-preset"));
        var isActive =
          (target >= 55 && splitPct >= 55) || (target <= 45 && splitPct <= 45);
        btn.classList.toggle("is-active", isActive);
      });
    };

    var splitFromClientX = function (clientX) {
      if (!slider) return;
      var rect = slider.getBoundingClientRect();
      if (rect.width <= 0) return;
      applySplit(((clientX - rect.left) / rect.width) * 100, false);
    };

    if (slider) {
      slider.addEventListener("pointerdown", function (e) {
        if (activePointerId !== null) return;
        activePointerId = e.pointerId;
        slider.classList.add("is-dragging");
        if (slider.setPointerCapture) {
          slider.setPointerCapture(e.pointerId);
        }
        splitFromClientX(e.clientX);
      });

      slider.addEventListener("pointermove", function (e) {
        if (activePointerId !== e.pointerId) return;
        splitFromClientX(e.clientX);
      });

      var endDrag = function (e) {
        if (activePointerId !== e.pointerId) return;
        activePointerId = null;
        slider.classList.remove("is-dragging");
      };

      slider.addEventListener("pointerup", endDrag);
      slider.addEventListener("pointercancel", endDrag);

      slider.addEventListener("keydown", function (e) {
        if (e.key === "ArrowLeft") {
          e.preventDefault();
          applySplit(splitPct - 10, false);
        } else if (e.key === "ArrowRight") {
          e.preventDefault();
          applySplit(splitPct + 10, false);
        }
      });
    }

    presetBtns.forEach(function (btn) {
      btn.addEventListener("click", function () {
        var pct = Number(btn.getAttribute("data-mc-patina-preset"));
        if (!Number.isNaN(pct)) {
          applySplit(pct, true);
        }
      });
    });
  }

  // 3. Bag Drawer Sheet
  var bagTriggers = Array.prototype.slice.call(
    document.querySelectorAll("[data-mc-bag-trigger]")
  );
  var bagBackdrop = document.querySelector("[data-mc-bag-backdrop]");
  var bagCloseBtn = document.querySelector("[data-mc-bag-close]");

  var setBagOpen = function (open) {
    if (!bagBackdrop) return;
    if (open) {
      bagBackdrop.removeAttribute("hidden");
      if (bagCloseBtn) bagCloseBtn.focus();
    } else {
      bagBackdrop.setAttribute("hidden", "");
    }
  };

  bagTriggers.forEach(function (trigger) {
    trigger.addEventListener("click", function () {
      setBagOpen(true);
    });
  });

  if (bagCloseBtn) {
    bagCloseBtn.addEventListener("click", function () {
      setBagOpen(false);
    });
  }

  if (bagBackdrop) {
    bagBackdrop.addEventListener("click", function (e) {
      if (e.target === bagBackdrop) {
        setBagOpen(false);
      }
    });
  }

  window.addEventListener("keydown", function (e) {
    if (e.key === "Escape" && bagBackdrop && !bagBackdrop.hasAttribute("hidden")) {
      setBagOpen(false);
    }
  });

  // 4. Product Detail Variant Selector & Care Accordion
  var variantBtns = Array.prototype.slice.call(
    document.querySelectorAll("[data-mc-variant-btn]")
  );
  var activePriceEl = document.querySelector("[data-mc-active-price]");
  var activeStatusEl = document.querySelector("[data-mc-active-status]");
  var activeVariantLabelEl = document.querySelector("[data-mc-active-variant-label]");

  variantBtns.forEach(function (btn) {
    btn.addEventListener("click", function () {
      variantBtns.forEach(function (other) {
        var selected = other === btn;
        other.classList.toggle("is-selected", selected);
        other.setAttribute("aria-pressed", selected ? "true" : "false");
      });
      if (activePriceEl) {
        activePriceEl.textContent = btn.getAttribute("data-price") || "";
      }
      if (activeStatusEl) {
        activeStatusEl.textContent = btn.getAttribute("data-status") || "";
      }
      if (activeVariantLabelEl) {
        activeVariantLabelEl.textContent = btn.getAttribute("data-variant-title") || "";
      }
    });
  });

  var accordionBtns = Array.prototype.slice.call(
    document.querySelectorAll("[data-mc-accordion-btn]")
  );
  accordionBtns.forEach(function (btn) {
    btn.addEventListener("click", function () {
      var targetId = btn.getAttribute("aria-controls");
      var panel = targetId ? document.getElementById(targetId) : null;
      var expanded = btn.getAttribute("aria-expanded") === "true";
      btn.setAttribute("aria-expanded", expanded ? "false" : "true");
      if (panel) {
        if (expanded) {
          panel.setAttribute("hidden", "");
        } else {
          panel.removeAttribute("hidden");
        }
      }
    });
  });
})();
