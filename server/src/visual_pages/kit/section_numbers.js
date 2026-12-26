/* The number of a section heading and of the headings under it (`data-gx-n`, written by gxserver: server/src/visual_pages/section_numbers.rs), drawn in front of its words, and of its link in a contents list. It runs once the page is set up: until then a heading's words are read as a choice's label or a row's answer, and the number must be in none of them. A heading whose own words start with its number (`data-gx-own`) gets none. */
function drawSectionNumbers(){
  Array.prototype.forEach.call(document.querySelectorAll("[data-gx-n]:not([data-gx-own])"),function(e){
    var at=e.querySelector(":scope>.gx-row-label,:scope>.gx-row-glabel,:scope>.gx-row-title>.gx-row-label")||e;
    if(at.querySelector(":scope>.gx-n,:scope>.gx-n-line>.gx-n"))return;
    var n=el("span","gx-n",e.getAttribute("data-gx-n")+" "),first=at.firstChild;
    while(first&&first.nodeType===3&&!first.data.trim())first=first.nextSibling;
    /* In a row of parts (a heading with its Pick button) the number stays on the first line of the words. */
    if(first&&first.nodeType===3&&/flex|grid/.test(getComputedStyle(at).display)){
      var line=el("span","gx-n-line");at.insertBefore(line,first);
      while(first&&(first.nodeType===3||first.nodeType===1&&/^(A|B|I|EM|STRONG|CODE|MARK|S|U)$/.test(first.tagName))){var next=first.nextSibling;line.append(first);first=next;}
      at=line;first=at.firstChild;
    }
    at.insertBefore(n,first);
  });
}
