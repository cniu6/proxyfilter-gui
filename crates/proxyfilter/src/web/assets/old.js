// For Internet Explorer and others that cannot show the window: say so.
(function () {
  var request = new XMLHttpRequest();
  request.open('GET', '/api/session');
  request.onload = function () {
    var note = document.createElement('p');
    note.setAttribute('role', 'alert');
    note.appendChild(document.createTextNode(JSON.parse(request.responseText).text.oldBrowser));
    var sign = document.getElementById('sign-in');
    sign.parentNode.insertBefore(note, sign);
  };
  request.send();
}());
