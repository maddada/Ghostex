/* The number of every section, picture, option, row and question (`data-gx-n`, written by gxserver: server/src/visual_pages/section_numbers.rs), drawn in front of its words. It runs once the page is set up: until then a heading's words are read as a choice's label or a row's answer, and the number must be in none of them. An element whose own words start with its number (`data-gx-own`) gets none. */
function drawSectionNumbers(){
  function put(at,text){
    if(!at||at.querySelector(":scope>.gx-n,:scope>.gx-n-line>.gx-n"))return;
    var n=el("span","gx-n",text),first=at.firstChild;n.dir="ltr";
    while(first&&first.nodeType===3&&!first.data.trim())first=first.nextSibling;
    /* In a row of parts (a heading with its Pick button) the number stays on the first line of the words. */
    if(first&&first.nodeType===3&&/flex|grid/.test(getComputedStyle(at).display)){
      var line=el("span","gx-n-line");at.insertBefore(line,first);
      while(first&&(first.nodeType===3||first.nodeType===1&&/^(A|B|I|EM|STRONG|CODE|MARK|S|U)$/.test(first.tagName))){var next=first.nextSibling;line.append(first);first=next;}
      at=line;first=at.firstChild;
    }
    at.insertBefore(n,first);n.after(document.createTextNode(" "));
  }
  Array.prototype.forEach.call(document.querySelectorAll("[data-gx-n]:not([data-gx-own])"),function(e){
    var text=e.getAttribute("data-gx-n"),at=e;
    if(e.tagName==="GX-QUESTION")at=e.querySelector(".gx-q-heading");
    else if(e.hasAttribute("data-tab")&&e.parentElement&&e.parentElement.tagName==="GX-TABS"){
      var panes=Array.prototype.filter.call(e.parentElement.children,function(c){return c.hasAttribute("data-tab");}),bar=e.parentElement.querySelector(":scope>.gx-seg");
      at=bar&&bar.children[panes.indexOf(e)];
    }else if(e.tagName==="FIGURE"){
      at=e.querySelector("figcaption");
      if(!at){at=el("figcaption","gx-n-caption");e.append(at);}
    }else if(e.matches(".gx-row"))at=e.tagName==="TR"?e.cells[1]:e.querySelector(".gx-row-label");
    else if(e.matches(CARD_SEL)&&!/^H[1-6]$/.test(e.tagName))at=e.querySelector(".gx-option-label");
    else at=e.querySelector(":scope>.gx-row-label,:scope>.gx-row-glabel,:scope>.gx-row-title>.gx-row-label")||e;
    put(at,text);
  });
}
