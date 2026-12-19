/* Rashy site behaviour. Every page keeps its content readable without this file. */
(function () {
  'use strict';

  var root = document.documentElement;
  if (!root.classList.contains('js')) root.classList.add('js');

  var reduceQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
  function prefersReduced() {
    return reduceQuery.matches;
  }

  /* Header gains a border and shadow after the first scroll. */
  var header = document.querySelector('.site-header');
  if (header) {
    var onScroll = function () {
      header.classList.toggle('is-scrolled', window.scrollY > 8);
    };
    onScroll();
    window.addEventListener('scroll', onScroll, { passive: true });
  }

  /* Reveal blocks and grow benchmark bars once they enter the viewport. */
  var revealTargets = Array.prototype.slice.call(
    document.querySelectorAll('.reveal, .bench-panel')
  );

  function markIn(el) {
    el.classList.add('is-in');
  }

  if (!('IntersectionObserver' in window)) {
    revealTargets.forEach(markIn);
  } else {
    var revealObserver = new IntersectionObserver(
      function (entries) {
        entries.forEach(function (entry) {
          if (!entry.isIntersecting) return;
          markIn(entry.target);
          revealObserver.unobserve(entry.target);
        });
      },
      { rootMargin: '0px 0px -10% 0px', threshold: 0.12 }
    );
    revealTargets.forEach(function (el) {
      revealObserver.observe(el);
    });
  }

  /* A hidden benchmark panel cannot animate while display:none, so the
     visible panel is marked in as soon as a tab is chosen. */
  Array.prototype.forEach.call(
    document.querySelectorAll('.tab-input'),
    function (input) {
      input.addEventListener('change', function () {
        Array.prototype.forEach.call(
          document.querySelectorAll('.bench-panel'),
          function (panel) {
            if (getComputedStyle(panel).display !== 'none') markIn(panel);
          }
        );
      });
    }
  );

  /* Demo: type the reply, pause at the safety gate, then send. */
  var demo = document.querySelector('.demo');
  if (demo) {
    var typed = demo.querySelector('.demo-typed');
    var fullText = typed ? typed.textContent : '';
    var typeStep = demo.querySelector('.demo-step-type');
    var confirmStep = demo.querySelector('.demo-step-confirm');
    var timers = [];
    var hasPlayed = false;

    var clearTimers = function () {
      timers.forEach(window.clearTimeout);
      timers = [];
    };
    var later = function (fn, ms) {
      timers.push(window.setTimeout(fn, ms));
    };
    var setStep = function (step) {
      if (step) demo.dataset.step = step;
      else delete demo.dataset.step;
    };
    var setStepState = function (li, state) {
      if (!li) return;
      li.classList.toggle('is-now', state === 'now');
      if (state === 'done') li.classList.add('done');
      if (!state) li.classList.remove('done');
    };

    var settle = function () {
      clearTimers();
      demo.classList.remove('is-typing');
      if (typed) typed.textContent = fullText;
      setStepState(typeStep, 'done');
      setStepState(confirmStep, 'now');
      setStep('confirm');
    };

    var finish = function () {
      setStepState(confirmStep, 'done');
      setStep('sent');
    };

    var play = function () {
      clearTimers();
      demo.classList.remove('is-typing');
      setStepState(typeStep, null);
      setStepState(confirmStep, null);
      if (!typed || !fullText) {
        settle();
        return;
      }
      if (prefersReduced()) {
        settle();
        return;
      }
      typed.textContent = '';
      setStep('');
      typeStep && typeStep.classList.add('is-now');
      demo.classList.add('is-typing');

      var i = 0;
      var tick = function () {
        i += 1;
        typed.textContent = fullText.slice(0, i);
        if (i < fullText.length) {
          later(tick, 24 + Math.round(Math.random() * 26));
          return;
        }
        demo.classList.remove('is-typing');
        setStepState(typeStep, 'done');
        setStepState(confirmStep, 'now');
        setStep('confirm');
        later(finish, 1500);
      };
      later(tick, 420);
    };

    Array.prototype.forEach.call(
      document.querySelectorAll('[data-demo-replay]'),
      function (btn) {
        btn.addEventListener('click', function () {
          play();
        });
      }
    );

    Array.prototype.forEach.call(
      document.querySelectorAll('[data-demo-run]'),
      function (btn) {
        btn.addEventListener('click', function () {
          if (prefersReduced()) {
            settle();
          } else {
            demo.scrollIntoView({ behavior: 'smooth', block: 'center' });
            play();
          }
        });
      }
    );

    /* Play once when the mock first comes into view, so a reader who scrolls
       to it sees the gate rather than a frozen picture. */
    if ('IntersectionObserver' in window && !prefersReduced()) {
      var demoObserver = new IntersectionObserver(
        function (entries) {
          entries.forEach(function (entry) {
            if (!entry.isIntersecting || hasPlayed) return;
            hasPlayed = true;
            demoObserver.disconnect();
            play();
          });
        },
        { threshold: 0.4 }
      );
      demoObserver.observe(demo);
    }

    if (reduceQuery.addEventListener) {
      reduceQuery.addEventListener('change', function () {
        if (prefersReduced()) settle();
      });
    }
  }

  /* Copy buttons for the install commands. */
  Array.prototype.forEach.call(
    document.querySelectorAll('[data-copy-target]'),
    function (btn) {
      var status = document.querySelector('[data-copy-status]');
      var label = btn.querySelector('span[aria-hidden="true"]');
      var reset = null;

      var announce = function (message) {
        if (status) status.textContent = message;
      };

      var fallbackCopy = function (text) {
        var area = document.createElement('textarea');
        area.value = text;
        area.setAttribute('readonly', '');
        area.style.position = 'fixed';
        area.style.top = '-1000px';
        document.body.appendChild(area);
        area.select();
        var ok = false;
        try {
          ok = document.execCommand('copy');
        } catch (error) {
          ok = false;
        }
        document.body.removeChild(area);
        return ok;
      };

      var done = function (ok) {
        if (!ok) {
          announce('Copy failed. Select the commands and copy them by hand.');
          return;
        }
        announce('Copied the build commands.');
        btn.classList.add('is-copied');
        if (label) label.textContent = 'Copied';
        if (reset) window.clearTimeout(reset);
        reset = window.setTimeout(function () {
          btn.classList.remove('is-copied');
          if (label) label.textContent = 'Copy';
          announce('');
        }, 2200);
      };

      btn.addEventListener('click', function () {
        var source = document.getElementById(btn.getAttribute('data-copy-target'));
        if (!source) return;
        var text = source.textContent.replace(/\s+$/, '');
        if (navigator.clipboard && navigator.clipboard.writeText) {
          navigator.clipboard.writeText(text).then(
            function () {
              done(true);
            },
            function () {
              done(fallbackCopy(text));
            }
          );
          return;
        }
        done(fallbackCopy(text));
      });
    }
  );

  /* Use-case carousel. */
  var carousel = document.querySelector('[data-carousel]');
  if (carousel) {
    var step = function () {
      var card = carousel.querySelector('.use-card');
      var styles = window.getComputedStyle(carousel);
      var gap = parseFloat(styles.columnGap || styles.gap || '0') || 0;
      return card ? card.getBoundingClientRect().width + gap : carousel.clientWidth * 0.8;
    };
    var scrollBy = function (direction) {
      carousel.scrollBy({
        left: direction * step(),
        behavior: prefersReduced() ? 'auto' : 'smooth'
      });
    };
    var prev = document.querySelector('[data-carousel-prev]');
    var next = document.querySelector('[data-carousel-next]');
    if (prev) prev.addEventListener('click', function () { scrollBy(-1); });
    if (next) next.addEventListener('click', function () { scrollBy(1); });
  }

  /* Mobile menu: close it after a link, on Escape, or on an outside click. */
  var menu = document.querySelector('details.mobile-menu');
  if (menu) {
    var summary = menu.querySelector('summary');
    menu.addEventListener('click', function (event) {
      var link = event.target.closest ? event.target.closest('a') : null;
      if (link) menu.open = false;
    });
    document.addEventListener('keydown', function (event) {
      if (event.key !== 'Escape' || !menu.open) return;
      menu.open = false;
      if (summary) summary.focus();
    });
    document.addEventListener('click', function (event) {
      if (!menu.open) return;
      if (!menu.contains(event.target)) menu.open = false;
    });
  }
})();
