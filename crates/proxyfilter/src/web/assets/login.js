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
      location.replace('/app');
    } else {
      show(true);
    }
  }

  function signIn(token) {
    return post('/api/login', { token: token }).then(function (response) {
      return response.json().then(function (answer) {
        if (response.ok) {
          $('token').value = '';
          $('error').textContent = '';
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
    signIn($('token').value);
  });
  $('sign-out').addEventListener('click', function () {
    post('/api/logout', {}).then(function () { show(false); });
  });

  // A link from the program carries the token after '#', which is never sent
  // to the server with the address. Take it out of the address bar at once.
  var given = location.hash.indexOf('#token=') === 0 ? location.hash.slice(7) : '';
  if (given) {
    history.replaceState(null, '', location.pathname);
  }

  fetch('/api/session').then(function (response) { return response.json(); }).then(function (session) {
    text = session.text;
    hasApp = session.app;
    $('title').textContent = text.title;
    $('token-label').textContent = text.token;
    $('submit').textContent = text.submit;
    $('signed-in-text').textContent = text.signedIn;
    $('sign-out').textContent = text.signOut;
    if (given) {
      return signIn(given);
    }
    if (session.signedIn) {
      return enter();
    }
    show(false);
  });
})();
