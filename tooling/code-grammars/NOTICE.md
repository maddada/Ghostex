# Ghostex code-grammars component

Syntax colouring for SQL, Kotlin, C#, Swift, Scala, C++, Ruby, PHP, Elixir and PowerShell,
downloaded by Ghostex the first time it needs one of them. The library holds these
tree-sitter grammars and their queries, unchanged:

| Language | Crate | License |
|---|---|---|
| SQL | tree-sitter-sequel 0.3.13 | MIT |
| Kotlin | tree-sitter-kotlin-sg 0.4.1 | MIT |
| C# | tree-sitter-c-sharp 0.23.5 | MIT |
| Swift | tree-sitter-swift 0.7.4 | MIT |
| Scala | tree-sitter-scala 0.23.4 | MIT |
| C++ | tree-sitter-cpp 0.23.4 | MIT |
| Ruby | tree-sitter-ruby 0.23.1 | MIT |
| PHP | tree-sitter-php 0.24.2 | MIT |
| Elixir | tree-sitter-elixir 0.3.5 | Apache-2.0 |
| PowerShell | tree-sitter-powershell 0.26.6 | MIT |

The Kotlin highlight query and the PHP injection query are GPUI Kit's
(gpui-component, Apache-2.0). The C base highlight query for C++ is
tree-sitter-c's (MIT).
