/* A reply's "Change it": its words go into the note of the question it belongs to, where the reader changes them. */
(function(){
document.addEventListener("click",function(e){var b=e.target.closest&&e.target.closest(".gx-p-change");if(!b)return;var n=note(b),r=b.closest(".gx-p-reply");if(!n)return;
if(n.value.indexOf("Reply: ")<0){n.value=(n.value.trim()?n.value.trim()+"\n\n":"")+"Reply: "+r.querySelector(".gx-p-said").innerText.trim();n.dispatchEvent(new Event("input",{bubbles:true}))}n.focus();b.textContent="Change it in the note below"});
/* The question in the reply's own card, or the first one below it. */
function note(b){var c=b.closest(".gx-card"),q=c&&c.querySelector("gx-question");if(!q)q=[].slice.call(document.querySelectorAll("gx-question")).filter(function(x){return b.compareDocumentPosition(x)&4&&!x.closest(".gx-canvas")})[0];return q&&q.querySelector("textarea.gx-note")}
function offer(){[].slice.call(document.querySelectorAll(".gx-p-change")).forEach(function(b){b.hidden=!note(b)})}
addEventListener("load",offer);offer();
})();
