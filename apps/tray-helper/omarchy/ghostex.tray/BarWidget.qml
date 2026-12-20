// Ghostex on Omarchy's bar: the flower and the number of working agents in the bar's own font,
// and Ghostex's tray menu in a popup. The Ghostex tray helper writes what to show into
// $XDG_RUNTIME_DIR/ghostex-tray.json while Ghostex's server runs, and runs the rows chosen here
// (`ghostex-tray action <id>`); with no file the widget takes no room.
// CDXC:Tray 2026-12-06 DECISION in server/src/tray/supervisor.rs (Omarchy: a bar widget with the
// number as text; Stop server asks first).
import QtQuick
import QtQuick.Controls
import QtQuick.Effects
import Quickshell
import qs.Commons
import qs.Commons as Commons
import qs.Ui

BarWidget {
  id: root
  moduleName: "ghostex.tray"

  readonly property color foreground: bar ? bar.foreground : Commons.Color.foreground
  readonly property string fontFamily: bar ? bar.fontFamily : Style.font.family
  property string statePath: (Quickshell.env("XDG_RUNTIME_DIR") || "/tmp") + "/ghostex-tray.json"

  Commons.Translations { id: strings; directory: Qt.resolvedUrl("i18n") }
  Commons.WatchedFile { id: stateFile; path: root.statePath }

  // The helper's file, checked before anything reads it: a fixed schema, a bounded menu.
  readonly property var status: {
    var parsed = null
    try { parsed = JSON.parse(stateFile.text) } catch (error) { return null }
    if (!parsed || parsed.schema !== 1 || !Array.isArray(parsed.menu)) return null
    return parsed
  }
  readonly property bool shown: status !== null
  readonly property int working: shown ? Math.max(0, Math.min(999, Number(status.working) || 0)) : 0

  // The popup's level: the main menu, a submenu (by the keys that lead to it, so it stays open and
  // current while the helper rewrites the file), or Stop server's question.
  property bool popupOpen: false
  property var path: []
  property bool askingStop: false
  readonly property var level: {
    var found = { depth: 0, title: "", entries: shown ? status.menu : [] }
    for (var i = 0; i < path.length; i++) {
      var next = found.entries.find(entry => entry.kind === "submenu" && entry.key === path[i])
      if (!next || !Array.isArray(next.entries)) break
      found = { depth: i + 1, title: String(next.text || ""), entries: next.entries }
    }
    return found
  }
  // A submenu that went away stays closed when it comes back.
  onLevelChanged: if (level.depth < path.length) Qt.callLater(function() { if (level.depth < path.length) show(path.slice(0, level.depth)) })
  // Through text, so an update that changes nothing on this level leaves its rows alone.
  readonly property string rowsText: JSON.stringify(level.entries)
  readonly property var rows: JSON.parse(rowsText)
  readonly property string backText: (Commons.I18n.rightToLeft ? "\u203a  " : "\u2039  ") + level.title

  // What a row needs beside its label: Omarchy's padding and room for a mark after it.
  readonly property real rowChrome: Style.spacing.controlPaddingX * 3 + Style.font.body

  function show(keys) {
    flick.contentY = 0
    path = keys
  }

  function close() {
    popupOpen = false
    show([])
    askingStop = false
  }

  function act(action) {
    if (!shown || typeof action !== "string" || !/^[a-zA-Z:._0-9-]{1,200}$/.test(action)) return
    Util.execArgv([status.helper, "action", action, "--gxserver", status.gxserver, "--ghostex", status.ghostex])
    close()
  }

  function choose(entry) {
    if (entry.kind === "submenu") {
      show(path.slice(0, level.depth).concat([entry.key]))
    } else if (entry.action === "stop") {
      askingStop = true
    } else if (entry.kind === "item" || entry.kind === "check") {
      act(entry.action)
    }
  }

  visible: shown
  implicitWidth: shown ? content.implicitWidth + Style.space(16) : 0
  implicitHeight: barSize

  Row {
    id: content
    anchors.centerIn: parent
    spacing: Style.space(5)

    Item {
      anchors.verticalCenter: parent.verticalCenter
      width: Style.bar.iconSize
      height: Style.bar.iconSize

      Image {
        id: flower
        anchors.fill: parent
        source: Qt.resolvedUrl("flower.svg")
        sourceSize.width: Math.round(width * Screen.devicePixelRatio)
        sourceSize.height: Math.round(height * Screen.devicePixelRatio)
        visible: false
        layer.enabled: true
      }

      // The flower in the bar's foreground, as the tray recolours symbolic icons.
      Rectangle {
        anchors.fill: flower
        color: root.foreground
        layer.enabled: true
        layer.effect: MultiEffect {
          maskEnabled: true
          maskSource: flower
          maskThresholdMin: 0.5
          maskSpreadAtMin: 1.0
        }
      }
    }

    Text {
      anchors.verticalCenter: parent.verticalCenter
      visible: root.working > 0
      textFormat: Text.PlainText
      text: Commons.I18n.formatNumber(root.working)
      color: root.foreground
      font.family: root.fontFamily
      font.pixelSize: Style.bar.iconFont
    }
  }

  MouseArea {
    anchors.fill: parent
    hoverEnabled: true
    cursorShape: Qt.PointingHandCursor
    onClicked: root.popupOpen = !root.popupOpen
    onEntered: if (root.bar && root.shown) root.bar.showTooltip(root, String(root.status.tooltip || ""))
    onExited: if (root.bar) root.bar.hideTooltip(root)
  }

  PopupCard {
    id: popup
    anchorItem: root
    owner: root
    bar: root.bar
    open: root.popupOpen && root.shown
    // As wide as the widest row needs, from the usual popup width up.
    readonly property real menuWidth: Math.ceil(widest.implicitWidth) + 1 + root.rowChrome + scrollBar.room + popup.verticalContentInset
    contentWidth: popup.fittedContentWidth(Math.max(Style.space(280), root.askingStop ? 0 : menuWidth), Style.space(500))
    // Never taller than the screen: the rows scroll when they need more.
    contentHeight: popup.fittedContentHeight(root.askingStop ? question.implicitHeight : header.height + menu.implicitHeight)
    onVisibleChanged: if (!visible) root.close()

    // Every label of this level, one per line and never shown: its width is the widest row's.
    Text {
      id: widest
      visible: false
      textFormat: Text.PlainText
      text: (root.level.depth > 0 ? [root.backText] : []).concat(root.rows.map(row => String(row.text || ""))).join("\n")
      font.family: Style.font.family
      font.pixelSize: Style.font.body
    }

    // A submenu opens in place, with a row back that stays put while the rows scroll.
    Column {
      id: header
      visible: !root.askingStop && root.level.depth > 0
      width: parent.width
      height: visible ? implicitHeight : 0
      spacing: 0

      MenuRow {
        label: root.backText
        onTriggered: root.show(root.path.slice(0, root.level.depth - 1))
      }
      Separator {}
    }

    Flickable {
      id: flick
      visible: !root.askingStop
      anchors.top: header.bottom
      anchors.left: parent.left
      anchors.right: parent.right
      anchors.bottom: parent.bottom
      contentWidth: width
      contentHeight: menu.implicitHeight
      clip: true
      boundsBehavior: Flickable.StopAtBounds
      flickableDirection: Flickable.VerticalFlick
      interactive: contentHeight > height + 1

      ScrollBar.vertical: ScrollBar {
        id: scrollBar
        readonly property real room: flick.interactive ? width : 0
        policy: flick.interactive ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
      }

      WheelScroll { flickable: flick }

      Column {
        id: menu
        width: flick.width - scrollBar.room
        spacing: 0

        Repeater {
          model: root.rows
          delegate: Loader {
            required property var modelData
            width: menu.width
            sourceComponent: modelData.kind === "separator" ? separatorRow
              : modelData.kind === "label" ? labelRow : entryRow

            Component {
              id: separatorRow
              Separator {}
            }

            Component {
              id: labelRow
              Item {
                width: menu.width
                implicitHeight: Style.spacing.popupRowHeight
                Text {
                  anchors.verticalCenter: parent.verticalCenter
                  anchors.left: parent.left
                  anchors.leftMargin: Style.spacing.controlPaddingX
                  anchors.right: parent.right
                  anchors.rightMargin: Style.spacing.controlPaddingX
                  textFormat: Text.PlainText
                  text: String(modelData.text || "")
                  color: Commons.Color.popups.text
                  opacity: 0.6
                  elide: Text.ElideRight
                  font.family: Style.font.family
                  font.pixelSize: Style.font.body
                }
              }
            }

            Component {
              id: entryRow
              MenuRow {
                label: String(modelData.text || "")
                checked: modelData.kind === "check" && modelData.checked === true
                submenu: modelData.kind === "submenu"
                onTriggered: root.choose(modelData)
              }
            }
          }
        }
      }
    }

    // Stop server asks first, saying how many agents are working.
    Column {
      id: question
      visible: root.askingStop
      width: parent.width
      spacing: 0

      Text {
        width: parent.width
        leftPadding: Style.spacing.controlPaddingX
        rightPadding: Style.spacing.controlPaddingX
        textFormat: Text.PlainText
        text: strings.t("stop.title")
        color: Commons.Color.popups.text
        font.family: Style.font.family
        font.pixelSize: Style.font.body
        font.bold: true
      }
      Text {
        width: parent.width
        topPadding: Style.space(4)
        bottomPadding: Style.space(6)
        leftPadding: Style.spacing.controlPaddingX
        rightPadding: Style.spacing.controlPaddingX
        wrapMode: Text.Wrap
        textFormat: Text.PlainText
        text: root.shown ? String(root.status.stopDetail || "") : ""
        color: Commons.Color.popups.text
        opacity: 0.75
        font.family: Style.font.family
        font.pixelSize: Style.font.body
      }
      Separator {}
      PopupMenuRow {
        text: strings.t("stop.confirm")
        onTriggered: root.act("stop")
      }
      PopupMenuRow {
        text: strings.t("stop.cancel")
        onTriggered: root.askingStop = false
      }
    }
  }

  // Omarchy's row, with a label too long for it ended in "…" instead of cut.
  component MenuRow: PopupMenuRow {
    id: menuRow
    property string label: ""
    text: shortened.elidedText
    TextMetrics {
      id: shortened
      text: menuRow.label
      font.family: Style.font.family
      font.pixelSize: Style.font.body
      elide: Text.ElideRight
      elideWidth: Math.max(0, menuRow.width - root.rowChrome)
    }
  }

  component Separator: Item {
    width: parent ? parent.width : 0
    implicitHeight: Style.space(11)
    Rectangle {
      anchors.left: parent.left
      anchors.leftMargin: Style.spacing.controlPaddingX
      anchors.right: parent.right
      anchors.rightMargin: Style.spacing.controlPaddingX
      anchors.verticalCenter: parent.verticalCenter
      height: 1
      color: Commons.Color.popups.border
      opacity: 0.45
    }
  }
}
