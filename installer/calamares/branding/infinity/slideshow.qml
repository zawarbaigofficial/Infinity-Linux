import QtQuick 2.0
import calamares.slideshow 1.0

Presentation {
    id: presentation
    Timer {
        interval: 10000
        running: true
        repeat: true
        onTriggered: presentation.nextSlide()
    }

    Slide {
        anchors.fill: parent
        Rectangle {
            anchors.fill: parent
            color: "#0b1220"
            Column {
                anchors.centerIn: parent
                spacing: 20
                Text {
                    text: "Welcome to Infinity OS"
                    color: "#ffffff"
                    font.pixelSize: 28
                    font.bold: true
                    anchors.horizontalCenter: parent.horizontalCenter
                }
                Text {
                    text: "A lightning-fast, minimalist Wayland desktop built for power users."
                    color: "#a0aec0"
                    font.pixelSize: 16
                    anchors.horizontalCenter: parent.horizontalCenter
                }
            }
        }
    }

    Slide {
        anchors.fill: parent
        Rectangle {
            anchors.fill: parent
            color: "#0b1220"
            Column {
                anchors.centerIn: parent
                spacing: 20
                Text {
                    text: "Labwc Wayland Environment"
                    color: "#ffffff"
                    font.pixelSize: 28
                    font.bold: true
                    anchors.horizontalCenter: parent.horizontalCenter
                }
                Text {
                    text: "Clean, efficient window management with zero systemd/logind bloat."
                    color: "#a0aec0"
                    font.pixelSize: 16
                    anchors.horizontalCenter: parent.horizontalCenter
                }
            }
        }
    }
}
