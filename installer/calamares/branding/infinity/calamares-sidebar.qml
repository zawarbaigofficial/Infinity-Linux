/*
 * Infinity OS - Calamares QML Sidebar
 *
 * Why a QML sidebar is required:
 * The default Calamares C++/QtWidget sidebar (ProgressTreeView) does not support
 * clickable step items for direct user navigation. Using 'sidebar: qml' allows us to
 * build a fully interactive sidebar.
 *
 * ViewManager API & Validation Guard:
 * Calamares ViewManager provides step-by-step navigation methods next() and back(),
 * but does NOT expose a direct jump (e.g. goToStep) method. Crucially, calling next()
 * does NOT internally verify ViewManager.nextEnabled (which indicates whether current
 * step requirements like partitioning or user creation are completed). Therefore,
 * our QML implementation must check ViewManager.nextEnabled (or backEnabled) before
 * each next() / back() call in order to prevent bypassing step validation.
 */

import QtQuick
import io.calamares.core 1.0

Rectangle {
    id: root
    implicitWidth: 200
    implicitHeight: 520
    color: "#0b1220"

    function goToStep(target) {
        var cur = ViewManager.currentStepIndex;

        // Do not allow clicking away during installation (exec index 6) or finished (index 7), or clicking on them
        if (cur > 5 || target > 5) return;

        if (target === cur) return;

        var maxGuard = 16;
        var loops = 0;

        if (target > cur) {
            while (ViewManager.currentStepIndex < target && ViewManager.nextEnabled && loops < maxGuard) {
                var prevIndex = ViewManager.currentStepIndex;
                ViewManager.next();
                loops++;
                // Stop if step did not advance (e.g., sub-page prompt or unfulfilled validation)
                if (ViewManager.currentStepIndex === prevIndex) {
                    break;
                }
            }
        } else if (target < cur) {
            while (ViewManager.currentStepIndex > target && ViewManager.backEnabled && loops < maxGuard) {
                var prevBackIndex = ViewManager.currentStepIndex;
                ViewManager.back();
                loops++;
                if (ViewManager.currentStepIndex === prevBackIndex) {
                    break;
                }
            }
        }
    }

    Column {
        id: header
        width: parent.width
        spacing: 12
        topPadding: 24
        bottomPadding: 20

        Image {
            anchors.horizontalCenter: parent.horizontalCenter
            source: "logo.png"
            width: 80
            height: 80
            fillMode: Image.PreserveAspectFit
        }

        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "Infinity Linux"
            color: "#ffffff"
            font.bold: true
            font.pixelSize: 16
        }
    }

    ListView {
        id: stepList
        anchors.top: header.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        model: ViewManager
        currentIndex: ViewManager.currentStepIndex
        interactive: false

        delegate: Rectangle {
            width: ListView.view.width
            height: 40

            readonly property bool isCurrent: index === ViewManager.currentStepIndex
            readonly property bool isClickable: index <= 5 && ViewManager.currentStepIndex <= 5 && !isCurrent
            readonly property bool isDimmed: index >= 6

            opacity: isDimmed ? 0.55 : 1.0
            color: isCurrent ? "#4dff7c" : (stepMouse.containsMouse && isClickable ? "#16233d" : "transparent")

            Text {
                anchors.left: parent.left
                anchors.leftMargin: 16
                anchors.right: parent.right
                anchors.rightMargin: 16
                anchors.verticalCenter: parent.verticalCenter
                text: model.display !== undefined ? model.display : ""
                color: isCurrent ? "#0b1220" : "#ffffff"
                font.bold: isCurrent
                font.pixelSize: 14
                elide: Text.ElideRight
            }

            MouseArea {
                id: stepMouse
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: isClickable ? Qt.PointingHandCursor : Qt.ArrowCursor
                onClicked: {
                    if (isClickable) {
                        goToStep(index);
                    }
                }
            }
        }
    }
}
