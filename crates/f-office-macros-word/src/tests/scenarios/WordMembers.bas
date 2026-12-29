Attribute VB_Name = "WordMembers"
Option Explicit

' Additional Word document editing scenarios. members.json says which document each one
' starts with. The range that a scenario leaves goes into WordScenarios.Probed.
Private log As String

Private Sub Note(ByVal text As String)
    log = log & text & ";"
End Sub

Private Sub NoteError(ByVal label As String)
    Note label & "=" & Err.Number & " " & Err.Description
    Err.Clear
End Sub

Private Sub NotePlace(ByVal label As String, ByVal place As Object)
    Note label & "=" & place.Start & "," & place.End
End Sub

Private Function Finish() As String
    Finish = log
    log = ""
End Function

Private Sub Probe(ByVal from As Long, ByVal upto As Long)
    Set WordScenarios.Probed = ActiveDocument.Range(from, upto)
End Sub

' InsertAfter and InsertBefore on a part of the text.
Public Sub After()
    Probe 1, 3
    WordScenarios.Probed.InsertAfter "XY"
End Sub

Public Sub Before()
    Probe 1, 3
    WordScenarios.Probed.InsertBefore "XY"
End Sub

Public Sub AfterEmpty()
    Probe 2, 2
    WordScenarios.Probed.InsertAfter "XY"
End Sub

Public Sub BeforeEmpty()
    Probe 2, 2
    WordScenarios.Probed.InsertBefore "XY"
End Sub

' The end of the document, and the end of a paragraph that is not the last.
Public Sub AfterContent()
    Set WordScenarios.Probed = ActiveDocument.Content
    WordScenarios.Probed.InsertAfter "XY"
End Sub

Public Sub BeforeContent()
    Set WordScenarios.Probed = ActiveDocument.Content
    WordScenarios.Probed.InsertBefore "XY"
End Sub

Public Sub AfterWholeParagraph()
    Probe 0, 6
    WordScenarios.Probed.InsertAfter "XY"
End Sub

Public Sub AfterParagraphText()
    Probe 0, 5
    WordScenarios.Probed.InsertAfter "XY"
End Sub

Public Sub BeforeSecondParagraph()
    Probe 6, 12
    WordScenarios.Probed.InsertBefore "XY"
End Sub

' What the new text looks like next to bold text.
Private Sub Embolden(ByVal from As Long, ByVal upto As Long)
    ActiveDocument.Range(from, upto).Font.Bold = True
End Sub

Public Sub AfterBold()
    Embolden 1, 3
    Probe 1, 3
    WordScenarios.Probed.InsertAfter "XY"
End Sub

Public Sub BeforeBold()
    Embolden 1, 3
    Probe 1, 3
    WordScenarios.Probed.InsertBefore "XY"
End Sub

Public Sub AfterPlainNextToBold()
    Embolden 3, 5
    Probe 1, 3
    WordScenarios.Probed.InsertAfter "XY"
End Sub

Public Sub BeforePlainNextToBold()
    Embolden 0, 1
    Probe 1, 3
    WordScenarios.Probed.InsertBefore "XY"
End Sub

Public Sub AfterMixed()
    Embolden 1, 2
    Probe 1, 3
    WordScenarios.Probed.InsertAfter "XY"
End Sub

Public Sub BeforeBoldSecondParagraph()
    Embolden 6, 8
    Probe 6, 8
    WordScenarios.Probed.InsertBefore "XY"
End Sub

Public Sub AfterBoldParagraph()
    Embolden 0, 6
    Probe 0, 6
    WordScenarios.Probed.InsertAfter "XY"
End Sub

Public Sub AfterBoldContent()
    ActiveDocument.Content.Font.Bold = True
    Set WordScenarios.Probed = ActiveDocument.Content
    WordScenarios.Probed.InsertAfter "XY"
End Sub

' Texts of other kinds.
Public Sub AfterParagraphEnd()
    Probe 1, 3
    WordScenarios.Probed.InsertAfter "X" & vbCr & "Y"
End Sub

Public Sub BeforeParagraphEnd()
    Probe 1, 3
    WordScenarios.Probed.InsertBefore "X" & vbCr & "Y"
End Sub

Public Sub AfterLineFeed()
    Probe 1, 3
    WordScenarios.Probed.InsertAfter "X" & vbLf & "Y"
End Sub

Public Sub AfterBothEnds()
    Probe 1, 3
    WordScenarios.Probed.InsertAfter "X" & vbCrLf & "Y"
End Sub

Public Function NoText() As String
    Probe 1, 3
    WordScenarios.Probed.InsertAfter ""
    NotePlace "after", WordScenarios.Probed
    WordScenarios.Probed.InsertBefore ""
    NotePlace "before", WordScenarios.Probed
    NoText = Finish()
End Function

Public Sub AfterNumber()
    Probe 1, 3
    WordScenarios.Probed.InsertAfter 12
End Sub

' Other ranges at the places where the text goes in.
Private Function Around(ByVal at_end As Boolean) As String
    Dim ends_there As Object
    Dim starts_there As Object
    Dim empty_there As Object
    Dim place As Long
    place = IIf(at_end, 3, 1)
    Probe 1, 3
    Set ends_there = ActiveDocument.Range(0, place)
    Set starts_there = ActiveDocument.Range(place, 4)
    Set empty_there = ActiveDocument.Range(place, place)
    If at_end Then
        WordScenarios.Probed.InsertAfter "XY"
    Else
        WordScenarios.Probed.InsertBefore "XY"
    End If
    NotePlace "ends", ends_there
    NotePlace "starts", starts_there
    NotePlace "empty", empty_there
    Around = Finish()
End Function

Public Function AfterAround() As String
    AfterAround = Around(True)
End Function

Public Function BeforeAround() As String
    BeforeAround = Around(False)
End Function

Public Function InsertRefused() As String
    On Error Resume Next
    Probe 1, 3
    WordScenarios.Probed.InsertAfter "XY"
    NoteError "after"
    WordScenarios.Probed.InsertBefore "XY"
    NoteError "before"
    WordScenarios.Probed.InsertAfter ""
    NoteError "nothing"
    WordScenarios.Probed.Font.Italic = True
    NoteError "italic"
    Note WordScenarios.Probed.Font.Italic
    InsertRefused = Finish()
End Function

' Duplicate gives a range of its own.
Public Function Duplicate() As String
    Dim copy As Object
    Probe 1, 3
    Set copy = WordScenarios.Probed.Duplicate
    Note copy Is WordScenarios.Probed
    NotePlace "copy", copy
    copy.SetRange 0, 5
    NotePlace "moved", copy
    NotePlace "first", WordScenarios.Probed
    copy.SetRange 1, 3
    copy.Text = "wide"
    NotePlace "edited", copy
    Duplicate = Finish()
End Function

' Collapse.
Private Sub TryCollapse(ByVal label As String, ByVal upto As Long, ByVal direction As Variant)
    Dim part As Object
    Set part = ActiveDocument.Range(1, upto)
    On Error Resume Next
    part.Collapse direction
    NoteError label
    NotePlace label, part
End Sub

Public Function Collapse() As String
    Dim part As Object
    Set part = ActiveDocument.Range(1, 3)
    part.Collapse
    NotePlace "default", part
    TryCollapse "start", 3, 1
    TryCollapse "end", 3, 0
    TryCollapse "true", 3, True
    TryCollapse "false", 3, False
    TryCollapse "paragraph", 6, 0
    TryCollapse "last", 13, 0
    Collapse = Finish()
End Function

Public Function CollapseWrong() As String
    Dim part As Object
    On Error Resume Next
    Set part = ActiveDocument.Range(1, 3)
    part.Collapse 2
    NoteError "two"
    NotePlace "two", part
    CollapseWrong = Finish()
End Function

' The end of the whole document, and new text there.
Public Function CollapseContent() As String
    On Error Resume Next
    Set WordScenarios.Probed = ActiveDocument.Content
    WordScenarios.Probed.Collapse 0
    NoteError "collapse"
    NotePlace "end", WordScenarios.Probed
    Note Len(WordScenarios.Probed.Text)
    WordScenarios.Probed.InsertAfter "XY"
    NoteError "insert"
    CollapseContent = Finish()
End Function

' SetRange, Start and End.
Private Sub TrySet(ByVal label As String, ByVal from As Long, ByVal upto As Long)
    Dim part As Object
    Set part = ActiveDocument.Range(1, 3)
    On Error Resume Next
    part.SetRange from, upto
    NoteError label
    NotePlace label, part
End Sub

Public Function SetPlaces() As String
    TrySet "wider", 0, 5
    TrySet "whole", 0, 6
    TrySet "backwards", 4, 2
    TrySet "past", 0, 7
    TrySet "far", 9, 12
    TrySet "last", 6, 6
    TrySet "negative", -1, 2
    SetPlaces = Finish()
End Function

Public Function SetStartAndEnd() As String
    Dim part As Object
    On Error Resume Next
    Set part = ActiveDocument.Range(1, 3)
    part.Start = 2
    NotePlace "start 2", part
    part.Start = 4
    NotePlace "start 4", part
    part.End = 1
    NotePlace "end 1", part
    part.End = 99
    NoteError "end 99"
    NotePlace "end 99", part
    part.Start = -1
    NoteError "start -1"
    NotePlace "start -1", part
    SetStartAndEnd = Finish()
End Function

' IsEqual and InRange.
Private Sub CompareTo(ByVal label As String, ByVal from As Long, ByVal upto As Long)
    Dim part As Object
    Set part = ActiveDocument.Range(from, upto)
    Note label & "=" & part.IsEqual(ActiveDocument.Range(1, 3)) & "," & part.InRange(ActiveDocument.Range(1, 3))
End Sub

Public Function Comparisons() As String
    Note VarType(ActiveDocument.Range(1, 3).IsEqual(ActiveDocument.Range(1, 3)))
    CompareTo "same", 1, 3
    CompareTo "inside", 1, 2
    CompareTo "over", 0, 2
    CompareTo "around", 0, 4
    CompareTo "empty at start", 1, 1
    CompareTo "empty inside", 2, 2
    CompareTo "empty at end", 3, 3
    CompareTo "after", 3, 5
    Comparisons = Finish()
End Function

' Italic, as BoldValues of WordScenarios.bas has it for bold.
Public Function ItalicValues() As String
    ActiveDocument.Range(0, 2).Font.Italic = True
    Note VarType(ActiveDocument.Range(0, 2).Font.Italic) & ":" & ActiveDocument.Range(0, 2).Font.Italic
    Note ActiveDocument.Range(3, 5).Font.Italic & "," & ActiveDocument.Range(0, 5).Font.Italic
    Note ActiveDocument.Range(1, 1).Font.Italic & "," & ActiveDocument.Range(4, 4).Font.Italic
    ActiveDocument.Range(3, 6).Font.Italic = 1
    ActiveDocument.Range(0, 1).Font.Italic = 0
    Dim i As Long
    For i = 0 To 5
        Note ActiveDocument.Range(i, i + 1).Font.Italic
    Next i
    ItalicValues = Finish()
End Function

Public Function ItalicKeepsBold() As String
    Embolden 0, 2
    ActiveDocument.Range(1, 3).Font.Italic = True
    ActiveDocument.Range(1, 3).InsertAfter "XY"
    Dim i As Long
    For i = 0 To 6
        Note ActiveDocument.Range(i, i + 1).Font.Bold & "," & ActiveDocument.Range(i, i + 1).Font.Italic
    Next i
    ItalicKeepsBold = Finish()
End Function

' wdToggle, on plain, bold and mixed text.
Public Function Toggle() As String
    ActiveDocument.Range(0, 2).Font.Bold = 9999998
    Note ActiveDocument.Range(0, 2).Font.Bold
    ActiveDocument.Range(1, 4).Font.Bold = 9999998
    Note ActiveDocument.Range(0, 5).Font.Bold
    ActiveDocument.Range(0, 1).Font.Bold = 9999998
    Toggle = Finish()
End Function

' A font of an empty range, and new text there.
Public Function EmptyFont() As String
    On Error Resume Next
    Probe 2, 2
    WordScenarios.Probed.Font.Bold = True
    NoteError "bold"
    Note WordScenarios.Probed.Font.Bold
    WordScenarios.Probed.InsertAfter "XY"
    NoteError "insert"
    EmptyFont = Finish()
End Function

' Underline, Size and Name, for the next members.
Public Function OtherFont() As String
    Dim part As Object
    Set part = ActiveDocument.Range(0, 2)
    Note VarType(part.Font.Underline) & ":" & part.Font.Underline
    part.Font.Underline = 1
    Note part.Font.Underline & "," & ActiveDocument.Range(0, 5).Font.Underline
    part.Font.Underline = 3
    Note part.Font.Underline
    part.Font.Underline = True
    Note part.Font.Underline
    part.Font.Underline = 0
    Note part.Font.Underline
    part.Font.Size = 14.5
    Note VarType(part.Font.Size) & ":" & part.Font.Size & "," & ActiveDocument.Range(0, 5).Font.Size
    part.Font.Size = 14.3
    Note part.Font.Size
    part.Font.Name = "Courier New"
    Note part.Font.Name & ",[" & ActiveDocument.Range(0, 5).Font.Name & "]"
    OtherFont = Finish()
End Function

Public Function WrongSize() As String
    On Error Resume Next
    ActiveDocument.Range(0, 2).Font.Size = 0
    NoteError "0"
    ActiveDocument.Range(0, 2).Font.Size = 1639
    NoteError "1639"
    ActiveDocument.Range(0, 2).Font.Underline = 5
    NoteError "underline 5"
    WrongSize = Finish()
End Function

' Paragraphs, for the next members.
Public Function Paragraphs() As String
    Dim each_one As Object
    Note ActiveDocument.Paragraphs.Count & "," & ActiveDocument.Range(2, 8).Paragraphs.Count
    Note ActiveDocument.Range(5, 6).Paragraphs.Count & "," & ActiveDocument.Range(6, 6).Paragraphs.Count
    NotePlace "one", ActiveDocument.Paragraphs(1).Range
    NotePlace "two", ActiveDocument.Paragraphs(2).Range
    NotePlace "part", ActiveDocument.Range(2, 8).Paragraphs(1).Range
    NotePlace "last", ActiveDocument.Paragraphs.Last.Range
    For Each each_one In ActiveDocument.Paragraphs
        NotePlace "each", each_one.Range
    Next each_one
    On Error Resume Next
    NotePlace "none", ActiveDocument.Paragraphs(0).Range
    NoteError "none"
    NotePlace "past", ActiveDocument.Paragraphs(3).Range
    NoteError "past"
    Paragraphs = Finish()
End Function

Public Sub ParagraphEnds()
    Set WordScenarios.Probed = ActiveDocument.Paragraphs(1).Range
    WordScenarios.Probed.InsertParagraphAfter
End Sub

Public Sub ParagraphEndsBefore()
    Set WordScenarios.Probed = ActiveDocument.Paragraphs(2).Range
    WordScenarios.Probed.InsertParagraphBefore
End Sub

Public Sub ParagraphEndsAtTheEnd()
    Set WordScenarios.Probed = ActiveDocument.Content
    WordScenarios.Probed.InsertParagraphAfter
    WordScenarios.Probed.InsertAfter "XY"
End Sub

' Additional edge cases.
Public Function ToggleMixed() As String
    Embolden 2, 4
    ActiveDocument.Range(1, 3).Font.Bold = 9999998
    Note ActiveDocument.Range(1, 3).Font.Bold
    ActiveDocument.Range(1, 3).Font.Italic = 9999998
    Note ActiveDocument.Range(1, 3).Font.Italic
    ActiveDocument.Range(1, 2).Font.Italic = 9999998
    Note ActiveDocument.Range(1, 2).Font.Italic & "," & ActiveDocument.Range(2, 3).Font.Italic
    ToggleMixed = Finish()
End Function

Public Function MorePlaces() As String
    TrySet "far and backwards", 9, 2
    TrySet "end and backwards", 6, 2
    TrySet "both negative", -3, -1
    MorePlaces = Finish()
End Function

Private Sub TryPlace(ByVal label As String, ByVal is_start As Boolean, ByVal place As Long)
    Dim part As Object
    Set part = ActiveDocument.Range(1, 3)
    On Error Resume Next
    If is_start Then
        part.Start = place
    Else
        part.End = place
    End If
    NoteError label
    NotePlace label, part
End Sub

Public Function MoreStartAndEnd() As String
    TryPlace "start 5", True, 5
    TryPlace "start 6", True, 6
    TryPlace "start 99", True, 99
    TryPlace "end 6", False, 6
    TryPlace "end -1", False, -1
    MoreStartAndEnd = Finish()
End Function

Private Sub CompareEmpty(ByVal label As String, ByVal from As Long, ByVal upto As Long)
    Dim part As Object
    Set part = ActiveDocument.Range(from, upto)
    Note label & "=" & part.IsEqual(ActiveDocument.Range(2, 2)) & "," & part.InRange(ActiveDocument.Range(2, 2))
End Sub

Public Function EmptyComparisons() As String
    CompareEmpty "same", 2, 2
    CompareEmpty "over", 1, 3
    CompareEmpty "before", 1, 1
    Note ActiveDocument.Range(5, 5).InRange(ActiveDocument.Content) & "," & ActiveDocument.Range(5, 6).InRange(ActiveDocument.Content)
    EmptyComparisons = Finish()
End Function

Public Function SizeSteps() As String
    Dim part As Object
    Dim size As Variant
    Set part = ActiveDocument.Range(0, 2)
    For Each size In Array(14.2, 14.25, 14.49, 14.7, 14.75, 14.99, 1, 1638)
        part.Font.Size = size
        Note size & "=" & part.Font.Size
    Next size
    SizeSteps = Finish()
End Function
