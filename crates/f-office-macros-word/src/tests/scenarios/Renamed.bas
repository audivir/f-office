Attribute VB_Name = "Renamed"
Option Explicit

' A macro of a project whose document module has the name "Letter" and holds no code.
Public Function Start() As String
    Start = ActiveDocument.Range(0, 2).Text
End Function
