/* A reply's "Change it": its words go into the note of the question it belongs to, where the reader changes them. */
(function(){
document.addEventListener("click",function(e){var b=e.target.closest&&e.target.closest(".gx-p-change");if(!b)return;var n=note(b),r=b.closest(".gx-p-reply");if(!n)return;
if(n.value.indexOf("Reply: ")<0){n.value=(n.value.trim()?n.value.trim()+"\n\n":"")+"Reply: "+r.querySelector(".gx-p-said").innerText.trim();n.dispatchEvent(new Event("input",{bubbles:true}))}(n.__gxBox||n).focus();b.textContent="Change it in the note below"});
/* The question in the reply's own card, or the first one below it, while its note can still be written in. */
function note(b){var c=b.closest(".gx-card"),q=c&&c.querySelector("gx-question");if(!q)q=[].slice.call(document.querySelectorAll("gx-question")).filter(function(x){return b.compareDocumentPosition(x)&4&&!x.closest(".gx-canvas")})[0];var n=q&&q.querySelector("textarea.gx-note");return n&&!n.readOnly&&!n.hidden?n:null}
function offer(){[].slice.call(document.querySelectorAll(".gx-p-change")).forEach(function(b){b.hidden=!note(b)})}
addEventListener("load",offer);addEventListener("DOMContentLoaded",offer);offer();
/* The kit locks the notes of what was sent or taken back, and opens them again. */
new MutationObserver(offer).observe(document.documentElement,{subtree:true,attributes:true,attributeFilter:["readonly"]});
})();
