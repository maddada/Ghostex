//! A `<video>` on a website in the Browser that Ghostex's CEF can't play (an HEVC MP4 on a computer
//! that can't decode HEVC, or a format Chromium doesn't know) is replaced by a tile with a
//! "Play ↗" pill that opens the file in the system's video player.
//!
//! CDXC:Browser 2026-12-12 DECISION:
//! User (Live pages Q1413, "thumb-pill"): the thumbnail with a "Play · 3:12 ↗" pill in its bottom-left corner that stands in for a video a Live page can't play (server/src/visual_pages/videos/tile.rs) also replaces a stuck `<video>` on websites in the Browser view. A video counts as stuck when the browser says it can't play its file (`MEDIA_ERR_SRC_NOT_SUPPORTED`, or no source it can use); the tile shows the page's own poster, else the file's name, since no frame of a file the browser can't decode is available. Clicking opens the file in the system player through the popup path (`system_player_media_url`), whose `#gx-player` mark sends an address without a video file name there too. A video from a `blob:` stream (a site's own player) is left alone.
//! CDXC:Browser 2026-12-27 WHY:
//! Chromium has no HEVC decoder of its own and uses the computer's; without one an HEVC MP4 raises no error: its sound plays over a black picture, with metadata loaded and `videoWidth` 0. A sound file in a `<video>` looks the same, so `videoWidth` counts only for a file with a video name, on a computer that says it can't play HEVC.
//! SEE-ALSO: site_requests.rs (`system_player_media_url`), app/browser_system_player.rs (the opening).

use cef::{CefString, Frame, ImplFrame};

use super::BROWSER_APP_OWNED_SCRIPT_URL;

const SCRIPT: &str = r##"(function(){if(window.__gxStuckVideo)return;window.__gxStuckVideo=1;
function addr(v){var s=v.currentSrc||v.getAttribute("src")||"";if(!s){var o=v.querySelector("source[src]");if(o)s=o.getAttribute("src")}try{return s?new URL(s,location.href).href:""}catch(e){return""}}
function nameOf(u){try{var p=decodeURIComponent(new URL(u).pathname.split("/").pop()||"");return p||new URL(u).hostname}catch(e){return"video"}}
function black(v){return v.readyState>0&&!v.videoWidth&&/\.(mp4|m4v|mov)$/i.test(addr(v).split(/[?#]/)[0])&&!v.canPlayType('video/mp4; codecs="hvc1.1.6.L93.B0"')}
function stuck(v){return(v.error&&v.error.code===4)||v.networkState===3||black(v)}
function len(v){var d=v.duration;if(!isFinite(d)||!(d>0))return"";d=Math.round(d);var h=Math.floor(d/3600),m=Math.floor(d/60)%60,s=d%60;return" · "+(h?h+":"+(m<10?"0":"")+m:m)+":"+(s<10?"0":"")+s}
function tile(v){if(window.__gxPageVideos||v.__gxTile||!v.parentNode)return;var u=addr(v);if(!/^(https?|file):/.test(u))return;v.__gxTile=1;
var r=v.getBoundingClientRect(),w=r.width||v.width||640,h=r.height||v.height||Math.round(w*9/16);
var a=document.createElement("a");a.href=u.indexOf("#")<0?u+"#gx-player":u;a.target="_blank";a.rel="noopener";a.setAttribute("data-gx-video-tile","");a.setAttribute("aria-label","Play "+nameOf(u));
a.style.cssText="position:relative;display:block;box-sizing:border-box;width:"+w+"px;max-width:100%;height:"+h+"px;border-radius:10px;overflow:hidden;text-decoration:none;background:"+(v.poster?"#111":"repeating-linear-gradient(45deg,#2a2a2a 0 12px,#323232 12px 24px)");
if(v.poster){var i=document.createElement("img");i.src=v.poster;i.alt="";i.style.cssText="display:block;width:100%;height:100%;object-fit:contain;margin:0;border:0";a.appendChild(i)}
else{var n=document.createElement("span");n.textContent=nameOf(u);n.style.cssText="position:absolute;left:12px;top:10px;right:12px;color:#ddd;font:13px/1.3 system-ui,sans-serif;overflow:hidden;text-overflow:ellipsis;white-space:nowrap";a.appendChild(n)}
var p=document.createElement("span");p.style.cssText="position:absolute;left:10px;bottom:10px;display:flex;align-items:center;gap:7px;padding:6px 12px 6px 10px;border-radius:999px;background:rgba(255,255,255,.94);color:#111;font:600 13px/1 system-ui,sans-serif;white-space:nowrap;box-shadow:0 4px 16px rgba(0,0,0,.4)";
var t=document.createElement("span");t.style.cssText="display:block;width:0;height:0;border-style:solid;border-width:5px 0 5px 8px;border-color:transparent transparent transparent #111";p.appendChild(t);p.appendChild(document.createTextNode("Play"+len(v)+" ↗"));a.appendChild(p);
v.parentNode.insertBefore(a,v);v.style.display="none";try{v.pause()}catch(e){}}
function check(v){setTimeout(function(){if(stuck(v))tile(v)},60)}
document.addEventListener("error",function(e){var t=e.target;if(!t||!t.tagName)return;if(t.tagName==="VIDEO")check(t);else if(t.tagName==="SOURCE"&&t.parentNode&&t.parentNode.tagName==="VIDEO")check(t.parentNode)},true);
document.addEventListener("loadedmetadata",function(e){var t=e.target;if(t&&t.tagName==="VIDEO"&&black(t))check(t)},true);
document.querySelectorAll("video").forEach(function(v){if(stuck(v))tile(v)});})();"##;

/// Runs the script in a Browser page's frame once it has loaded; it also catches videos the page
/// adds later, through their `error` and `loadedmetadata` events.
pub(crate) fn watch_frame(frame: &mut Frame) {
    let url = CefString::from(&frame.url()).to_string();
    if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("file://")) {
        return;
    }
    frame.execute_java_script(
        Some(&CefString::from(SCRIPT)),
        Some(&CefString::from(BROWSER_APP_OWNED_SCRIPT_URL)),
        1,
    );
}
