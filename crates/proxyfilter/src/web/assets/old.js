// For Internet Explorer and others that cannot show the window: say so.
// Written for Internet Explorer 8, the one a fresh Windows 7 has.
(function () {
  var request = new XMLHttpRequest();
  request.open('GET', 'api/session');
  request.onreadystatechange = function () {
    if (request.readyState !== 4 || request.status !== 200) {
      return;
    }
    var note = document.createElement('p');
    note.setAttribute('role', 'alert');
    note.appendChild(document.createTextNode(JSON.parse(request.responseText).text.oldBrowser));
    var sign = document.getElementById('sign-in');
    sign.parentNode.insertBefore(note, sign);
    sign.style.display = 'none';
    document.getElementById('signed-in').style.display = 'none';
  };
  request.send();
}());
