/* A tall picture opens at the place it is about. Its height is known once it is there. */
[].slice.call(document.querySelectorAll(".gx-p-tall")).forEach(function(b){var m=b.querySelector("img"),done=false;
function go(){if(done||!m||!m.naturalHeight)return;var h=b.scrollHeight-b.clientHeight;if(h<1)return;b.scrollTop=b.scrollHeight*(+b.dataset.at||0)/100-b.clientHeight/2;done=true}
if(m)m.addEventListener("load",go);go();addEventListener("load",go)});
