; ERB templates: HTML outside the tags, Ruby inside them. The crate only has a query for EJS,
; which puts JavaScript there.
((content) @injection.content
 (#set! injection.language "html")
 (#set! injection.combined))

((code) @injection.content
 (#set! injection.language "ruby")
 (#set! injection.combined))
