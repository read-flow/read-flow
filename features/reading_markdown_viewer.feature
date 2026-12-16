@reading_markdown_viewer
Feature: Standalone Markdown reader
  @cosmic
  Scenario: Opening a Markdown document
    Then a Markdown document can be parsed for the standalone reader

  @cosmic @feature:reading.markdown_mermaid
  Scenario: Rendering a Mermaid diagram
    Then a Mermaid code block is rendered as a diagram
