(function () {
  var chrome = document.querySelector("[data-site-chrome]");
  var sentinel = document.querySelector("[data-nav-sentinel]");
  if (!chrome || !sentinel) return;

  var setScrolled = function (scrolled) {
    chrome.setAttribute("data-scrolled", scrolled ? "true" : "false");
  };

  if ("IntersectionObserver" in window) {
    var observer = new IntersectionObserver(
      function (entries) {
        if (entries.length > 0) {
          setScrolled(!entries[0].isIntersecting);
        }
      },
      { threshold: 0 }
    );
    observer.observe(sentinel);
  }

  setScrolled(window.scrollY > 32);
})();
