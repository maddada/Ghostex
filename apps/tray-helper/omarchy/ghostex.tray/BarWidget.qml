// Ghostex on Omarchy's bar: the flower and the number of working agents in the bar's own font,
// and Ghostex's tray menu in a popup. The Ghostex tray helper writes what to show into
// $XDG_RUNTIME_DIR/ghostex-tray.json while Ghostex's server runs, and runs the rows chosen here
// (`ghostex-tray action <id>`); with no file the widget takes no room.
// CDXC:Tray 2026-12-06 DECISION in server/src/tray/supervisor.rs (Omarchy: a bar widget with the
// number as text; Stop server asks first).
import QtQuick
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

  // The popup's level: the main menu, a project's sessions, or Stop server's question.
  property bool popupOpen: false
  property var submenu: null
  property bool askingStop: false
  readonly property var rows: !shown ? [] : (submenu ? submenu.entries : status.menu).slice(0, 60)

  function close() {
    popupOpen = false
    submenu = null
    askingStop = false
  }

  function act(action) {
    if (!shown || typeof action !== "string" || !/^[a-zA-Z:._0-9-]{1,200}$/.test(action)) return
    Util.execArgv([status.helper, "action", action, "--gxserver", status.gxserver, "--ghostex", status.ghostex])
    close()
  }

  function choose(entry) {
    if (entry.kind === "submenu") {
      submenu = entry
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
    contentWidth: popup.fittedContentWidth(Style.space(280))
    contentHeight: popup.fittedContentHeight(root.askingStop ? question.implicitHeight : menu.implicitHeight, Style.space(480))
    onVisibleChanged: if (!visible) root.close()

    Column {
      id: menu
      visible: !root.askingStop
      width: parent.width
      spacing: 0

      // A project's sessions open in place, with a row back to the menu.
      PopupMenuRow {
        visible: root.submenu !== null
        text: (Commons.I18n.rightToLeft ? "\u203a  " : "\u2039  ") + (root.submenu ? String(root.submenu.text || "") : "")
        onTriggered: root.submenu = null
      }
      Separator { visible: root.submenu !== null }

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
            PopupMenuRow {
              width: menu.width
              text: String(modelData.text || "")
              checked: modelData.kind === "check" && modelData.checked === true
              submenu: modelData.kind === "submenu"
              onTriggered: root.choose(modelData)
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
