Attribute VB_Name = "HostTests"
Option Explicit

' Where the range of the last scenario lies, or nothing when it left none.
Public Function Bounds() As String
    If Not WordScenarios.Probed Is Nothing Then
        Bounds = WordScenarios.Probed.Start & "|" & WordScenarios.Probed.End
    End If
End Function

' What the other members of the host give, on the document "draft".
Public Function Members() As String
    Dim whole As Object
    Set whole = ActiveDocument.Content
    Members = (ActiveDocument Is ThisDocument) & ";" & whole.End & ";" & ActiveDocument.Range.End
    Members = Members & ";" & Application.ActiveDocument.Range(Start:=1, End:=3).Text
    Selection.SetRange 1, 3
    Members = Members & ";" & Selection.Start & "|" & Selection.End & ";" & Selection.Range.Text
    Members = Members & ";" & ActiveDocument.ReadOnly
End Function

' It edits, and then uses a member that the host does not have.
Public Sub StopsInTheMiddle()
    ActiveDocument.Range(0, 5).Text = "half"
    On Error Resume Next
    ActiveDocument.Range(0, 4).Style = "Heading 1"
    ActiveDocument.Range(0, 4).Text = "never"
End Sub

' It makes and drops many ranges.
Public Sub ManyRanges()
    Dim i As Long
    For i = 1 To 2000
        ActiveDocument.Range(0, 1).Font.Bold = (i Mod 2 = 0)
    Next i
End Sub

' It takes the document by the name of its module, which holds no code.
Public Function NamedDocument() As String
    NamedDocument = TextOf(ThisDocument)
End Function

Private Function TextOf(ByVal doc As ThisDocument) As String
    TextOf = doc.Range(0, 2).Text
End Function
