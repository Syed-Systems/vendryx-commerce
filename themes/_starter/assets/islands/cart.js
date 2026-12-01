(function () {
  if (window.__sthenoCartInit) {
    return;
  }
  window.__sthenoCartInit = true;

  function setCartCount(count) {
    var value = String(Math.max(0, Number(count) || 0));
    var nodes = document.querySelectorAll("[data-cart-count]");
    for (var i = 0; i < nodes.length; i += 1) {
      nodes[i].textContent = value;
    }
  }

  function sumCartCount(cart) {
    if (!cart || !Array.isArray(cart.items)) {
      return 0;
    }
    var total = 0;
    for (var i = 0; i < cart.items.length; i += 1) {
      var qty = Number(cart.items[i] && cart.items[i].quantity);
      if (Number.isFinite(qty) && qty > 0) {
        total += qty;
      }
    }
    return total;
  }

  function refreshCartCount() {
    fetch("/_sf/cart-count", {
      headers: { Accept: "application/json" }
    })
      .then(function (response) {
        if (!response.ok) {
          return null;
        }
        return response.json();
      })
      .then(function (data) {
        if (data && typeof data.count === "number") {
          setCartCount(data.count);
        }
      })
      .catch(function () {});
  }

  function handleCartFormSubmit(event) {
    var form = event.target;
    if (!form || typeof form.matches !== "function" || !form.matches("form[data-cart-form]")) {
      return;
    }
    event.preventDefault();

    var submitter = event.submitter || form.querySelector('button[type="submit"]');
    if (submitter) {
      submitter.disabled = true;
    }

    var feedback =
      form.querySelector("[data-cart-feedback]") ||
      document.querySelector("[data-cart-feedback]");
    if (feedback) {
      feedback.textContent = "";
    }

    var body = new URLSearchParams(new FormData(form));
    fetch(form.action, {
      method: "POST",
      headers: {
        Accept: "application/json",
        "Content-Type": "application/x-www-form-urlencoded"
      },
      body: body
    })
      .then(function (response) {
        return response
          .json()
          .catch(function () {
            return null;
          })
          .then(function (data) {
            return { ok: response.ok, data: data };
          });
      })
      .then(function (result) {
        if (!result.ok) {
          if (feedback) {
            feedback.textContent =
              result.data && result.data.message
                ? String(result.data.message)
                : "Could not update cart.";
          }
          return;
        }
        if (result.data && result.data.cart) {
          setCartCount(sumCartCount(result.data.cart));
        }
        if (document.querySelector("[data-cart-page]")) {
          window.location.reload();
          return;
        }
        if (feedback) {
          feedback.textContent = "Added to cart.";
        }
      })
      .catch(function () {
        if (feedback) {
          feedback.textContent = "Could not update cart.";
        }
      })
      .finally(function () {
        if (submitter) {
          submitter.disabled = false;
        }
      });
  }

  document.addEventListener("DOMContentLoaded", refreshCartCount);
  document.addEventListener("submit", handleCartFormSubmit);
})();
