'use strict';
(function () {
  var $ = function (id) { return document.getElementById(id); };
  var text = {};

  function post(path, body) {
    return fetch(path, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-ProxyFilter': '1' },
      body: JSON.stringify(body)
    });
  }

  function show(signedIn) {
    $('sign-in').hidden = signedIn;
    $('signed-in').hidden = !signedIn;
  }

  var hasApp = false;

  // Signed in: open the interface, when this build carries it.
  function enter() {
    if (hasApp) {
      location.replace('app');
    } else {
      show(true);
    }
  }

  function signIn(secret, already) {
    return post('api/login', { secret: secret }).then(function (response) {
      return response.json().then(function (answer) {
        if (response.ok) {
          $('secret').value = '';
          $('error').textContent = '';
          enter();
        } else if (already) {
          enter();
        } else {
          $('error').textContent = answer.error === 'wait' ? text.wait : text.wrong;
          show(false);
        }
      });
    });
  }

  $('sign-in').addEventListener('submit', function (event) {
    event.preventDefault();
    signIn($('secret').value);
  });
  $('sign-out').addEventListener('click', function () {
    post('api/logout', {}).then(function () { show(false); });
  });

  // A link from the program carries a one-time ticket or the token after '#',
  // which is never sent to the server with the address. Take it out of the
  // address bar at once.
  var link = /^#(?:ticket:|token=)(.+)$/.exec(location.hash);
  var given = link ? link[1] : '';
  if (given) {
    history.replaceState(null, '', location.pathname);
  }

  fetch('api/session').then(function (response) { return response.json(); }).then(function (session) {
    text = session.text;
    hasApp = session.app;
    $('title').textContent = text.title;
    $('secret-label').textContent = text.password;
    $('no-password').textContent = text.noPassword;
    $('no-password').hidden = session.passwordSet || session.local;
    $('submit').textContent = text.submit;
    $('signed-in-text').textContent = text.signedIn;
    $('sign-out').textContent = text.signOut;
    // A browser that is already in needs no ticket, unless it counts as another
    // device because it goes through a proxy: the ticket shows it is not.
    if (session.signedIn && (session.local || !given)) {
      return enter();
    }
    if (given) {
      return signIn(given, session.signedIn);
    }
    show(false);
  });
})();
