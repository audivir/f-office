Attribute VB_Name = "Commands"
Option Explicit

' It prints, and changes the first five characters of the document.
Public Sub Tidy()
    Debug.Print "first" & vbTab & "line"
    ActiveDocument.Range(0, 5).Text = "Done"
    Debug.Print "second line"
End Sub

' It puts its first argument in front of the document, and returns both.
Public Function Greet(ByVal name As String, ByVal count As Long) As String
    ActiveDocument.Range(0, 0).InsertBefore name
    Greet = name & "/" & (count + 1)
End Function

' It only reads.
Public Function Length() As Long
    Length = ActiveDocument.Content.End
End Function

' It changes the document, and then fails.
Public Sub Fails()
    Debug.Print "before"
    ActiveDocument.Range(0, 5).Text = "half"
    Err.Raise 5
End Sub

' It never ends.
Public Sub Spins()
    Do
    Loop
End Sub

' It asks for the document again and again.
Public Sub Asks()
    Dim i As Long
    Dim place As Long
    For i = 1 To 1000
        place = ActiveDocument.Content.End
    Next i
End Sub
