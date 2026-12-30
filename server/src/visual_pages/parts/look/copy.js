(function(){
/* A page has no clipboard of its own in every app it opens in: then the words are marked and copied the older way, and stay marked when even that is refused. */
function mark(t){var s=getSelection(),r=document.createRange();r.selectNodeContents(t);s.removeAllRanges();s.addRange(r)}
document.addEventListener("click",function(e){var b=e.target.closest&&e.target.closest(".gx-copy .gx-button");if(!b)return;var t=b.closest(".gx-copy").querySelector(".gx-copy-text");
function said(ok){b.textContent=ok?"Copied":"Marked, press Ctrl or Cmd + C";clearTimeout(b._t);b._t=setTimeout(function(){b.textContent="Copy"},2200)}
function older(){mark(t);var ok=false;try{ok=document.execCommand("copy")}catch(x){}if(ok)getSelection().removeAllRanges();said(ok)}
if(navigator.clipboard&&navigator.clipboard.writeText)navigator.clipboard.writeText(t.textContent).then(function(){said(true)},older);else older()});
})();
