@reading_multi_reader
Feature: Multiple readers open at once
  Documents can be read side by side: several readers stay open at the same
  time and are switched between from a tab strip in the left menu pane. The
  open set persists across page reload. COSMIC does not implement this yet
  (acknowledged gap).

  @pwa
  Scenario: Switching between open readers keeps both mounted
    Given a read-flow server is running with user "alice" and passphrase "correct-horse"
    And a document has been added to the library
    And another PDF document has been added to the library
    When I open the document for reading
    Then the EPUB content is displayed
    When I open the second document for reading
    Then the PDF pages are displayed again
    And both readers are listed in the switcher
    When I switch to the first reader
    Then the EPUB content is displayed again
    And the PDF reader is kept mounted but hidden
    When I close the second reader
    Then only the first reader remains open
    When I reload the page
    Then the open readers are still listed after reload
