@reading_markdown_viewer
Feature: Standalone Markdown reader
  @cosmic
  Scenario: Opening a Markdown document
    Then a Markdown document can be parsed for the standalone reader

  @cosmic @feature:reading.markdown_mermaid
  Scenario: Rendering a Mermaid diagram
    Then a Mermaid code block is rendered as a diagram

  @cosmic @feature:reading.markdown_plantuml
  Scenario: Rendering a PlantUML diagram
    Then a PlantUML code block is rendered as a diagram

  @cosmic @feature:reading.markdown_plantuml
  Scenario: Keeping a PlantUML block that does not render as code
    Then an unsupported PlantUML code block stays as code

  @cosmic @feature:reading.markdown_inline_images
  Scenario: Rendering an inline image
    Then a Markdown paragraph retains its inline image between its text
