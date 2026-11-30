(function () {
  "use strict";

  function initMobileNav() {
    var toggle = document.querySelector("[data-nav-toggle]");
    var drawer = document.querySelector("[data-mobile-drawer]");
    if (!toggle || !drawer) return;

    toggle.addEventListener("click", function () {
      var expanded = toggle.getAttribute("aria-expanded") === "true";
      toggle.setAttribute("aria-expanded", String(!expanded));
      drawer.hidden = expanded;
    });

    drawer.querySelectorAll("a").forEach(function (link) {
      link.addEventListener("click", function () {
        toggle.setAttribute("aria-expanded", "false");
        drawer.hidden = true;
      });
    });
  }

  function initCatalogControls() {
    var grid = document.querySelector("[data-catalog-grid]");
    if (!grid) return;

    var cards = Array.prototype.slice.call(grid.querySelectorAll("[data-product-card]"));
    var searchInputs = Array.prototype.slice.call(document.querySelectorAll("[data-search-input]"));
    var emptyState = document.querySelector("[data-empty-state]");
    var resetButtons = Array.prototype.slice.call(document.querySelectorAll("[data-search-reset]"));
    var prevBtn = document.querySelector("[data-carousel-prev]");
    var nextBtn = document.querySelector("[data-carousel-next]");
    var pageSize = Math.max(1, parseInt(grid.getAttribute("data-page-size") || "4", 10));
    var startIndex = 0;
    var activeQuery = "";

    function renderGrid() {
      var matching = cards.filter(function (card) {
        if (!activeQuery) return true;
        var haystack = (card.getAttribute("data-product-search") || "").toLowerCase();
        return haystack.indexOf(activeQuery) !== -1;
      });

      cards.forEach(function (card) {
        card.hidden = true;
      });

      if (emptyState) {
        emptyState.hidden = matching.length > 0 || cards.length === 0;
      }

      if (matching.length === 0) return;

      var useWindow = !activeQuery && prevBtn && nextBtn && matching.length > pageSize;
      if (useWindow) {
        var maxStart = Math.max(0, matching.length - pageSize);
        if (startIndex > maxStart) startIndex = 0;
        matching.slice(startIndex, startIndex + pageSize).forEach(function (card) {
          card.hidden = false;
        });
      } else {
        matching.forEach(function (card) {
          card.hidden = false;
        });
      }
    }

    searchInputs.forEach(function (input) {
      input.addEventListener("input", function () {
        var value = input.value.trim().toLowerCase();
        activeQuery = value;
        startIndex = 0;
        searchInputs.forEach(function (other) {
          if (other !== input) other.value = input.value;
        });
        renderGrid();
      });
    });

    resetButtons.forEach(function (btn) {
      btn.addEventListener("click", function () {
        activeQuery = "";
        startIndex = 0;
        searchInputs.forEach(function (input) {
          input.value = "";
        });
        renderGrid();
      });
    });

    if (prevBtn && nextBtn) {
      if (cards.length <= pageSize) {
        prevBtn.hidden = true;
        nextBtn.hidden = true;
      } else {
        prevBtn.addEventListener("click", function () {
          var maxStart = Math.max(0, cards.length - pageSize);
          startIndex = startIndex <= 0 ? maxStart : startIndex - 1;
          renderGrid();
        });
        nextBtn.addEventListener("click", function () {
          var maxStart = Math.max(0, cards.length - pageSize);
          startIndex = startIndex >= maxStart ? 0 : startIndex + 1;
          renderGrid();
        });
      }
    }

    renderGrid();
  }

  function initQuickView() {
    var dialog = document.querySelector("[data-quick-view-dialog]");
    if (!dialog || typeof dialog.showModal !== "function") return;

    var imgEl = dialog.querySelector("[data-qv-image]");
    var placeholderEl = dialog.querySelector("[data-qv-placeholder]");
    var titleEl = dialog.querySelector("[data-qv-title]");
    var priceEl = dialog.querySelector("[data-qv-price]");
    var descEl = dialog.querySelector("[data-qv-description]");
    var linkEl = dialog.querySelector("[data-qv-link]");
    var closeBtn = dialog.querySelector("[data-qv-close]");

    document.addEventListener("click", function (event) {
      var trigger = event.target.closest("[data-quick-view]");
      if (!trigger) return;

      var card = trigger.closest("[data-product-card]");
      if (!card) return;

      var title = card.getAttribute("data-product-title") || "";
      var price = card.getAttribute("data-product-price") || "";
      var desc = card.getAttribute("data-product-description") || "";
      var image = card.getAttribute("data-product-image") || "";
      var href = card.getAttribute("data-product-url") || "";

      if (titleEl) titleEl.textContent = title;
      if (priceEl) priceEl.textContent = price;
      if (descEl) descEl.textContent = desc;
      if (linkEl) linkEl.setAttribute("href", href);

      if (imgEl && placeholderEl) {
        if (image) {
          imgEl.setAttribute("src", image);
          imgEl.setAttribute("alt", title);
          imgEl.hidden = false;
          placeholderEl.hidden = true;
        } else {
          imgEl.removeAttribute("src");
          imgEl.hidden = true;
          placeholderEl.hidden = false;
          placeholderEl.textContent = title;
        }
      }

      dialog.showModal();
    });

    if (closeBtn) {
      closeBtn.addEventListener("click", function () {
        dialog.close();
      });
    }

    dialog.addEventListener("click", function (event) {
      if (event.target === dialog) {
        dialog.close();
      }
    });
  }

  function initProductDetail() {
    var mainImage = document.querySelector("[data-gallery-main]");
    var thumbs = Array.prototype.slice.call(document.querySelectorAll("[data-gallery-thumb]"));
    if (mainImage && thumbs.length > 0) {
      thumbs.forEach(function (thumb) {
        thumb.addEventListener("click", function () {
          var src = thumb.getAttribute("data-image-src");
          if (!src) return;
          mainImage.setAttribute("src", src);
          thumbs.forEach(function (other) {
            other.setAttribute("aria-pressed", String(other === thumb));
          });
        });
      });
    }

    var activePrice = document.querySelector("[data-active-price]");
    var pills = Array.prototype.slice.call(document.querySelectorAll("[data-variant-pill]"));
    if (activePrice && pills.length > 0) {
      pills.forEach(function (pill) {
        pill.addEventListener("click", function () {
          var formatted = pill.getAttribute("data-price-formatted") || "";
          if (formatted) {
            activePrice.textContent = formatted;
          }
          pills.forEach(function (other) {
            other.setAttribute("aria-pressed", String(other === pill));
          });
        });
      });
    }
  }

  initMobileNav();
  initCatalogControls();
  initQuickView();
  initProductDetail();
})();
